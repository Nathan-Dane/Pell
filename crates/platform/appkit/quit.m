#import "quit.h"
#import <objc/message.h>
#import <objc/runtime.h>

#ifdef PELL_NATIVE_CHECKS
static void (^observe)(PellQuitEvent);
void pell_observe_quit(void (^observer)(PellQuitEvent)) { observe = [observer copy]; }
#define RECORD_QUIT(event) do { if (observe) observe(event); } while (0)
#else
#define RECORD_QUIT(event) ((void)0)
#endif

static BOOL definedHere(Class target, SEL selector) {
    return class_getInstanceMethod(target, selector) !=
           class_getInstanceMethod(class_getSuperclass(target), selector);
}

static PellInstallResult add_method(Class target, SEL selector, IMP implementation,
                                    const char *encoding) {
    if (!implementation) return PellAdditionFailed;
    if (class_addMethod(target, selector, implementation, encoding)) return PellInstalled;
    imp_removeBlock(implementation);
    return definedHere(target, selector) ? PellAlreadyDefined : PellAdditionFailed;
}

static char closeGuardKey;

@implementation PellQuitGuard {
    NSTimer *_pending;
    BOOL _ticking;
    BOOL _blocked;
    NSTimer *_unwind;
    NSUInteger _terminateDepth;
    BOOL _retryAfterReturn;
}

- (BOOL)onMainThread { return NSThread.isMainThread; }

- (NSTimer *)arm:(NSApplication *)application {
    NSTimer *timer = nil;
    @try {
        timer = [NSTimer timerWithTimeInterval:0.020 repeats:YES block:^(NSTimer *fired) {
            [self fire:fired application:application];
        }];
        if (!timer) return nil;
        NSRunLoop *loop = NSRunLoop.mainRunLoop;
        [loop addTimer:timer forMode:NSDefaultRunLoopMode];
        [loop addTimer:timer forMode:NSModalPanelRunLoopMode];
        [loop addTimer:timer forMode:NSEventTrackingRunLoopMode];
        if (timer.valid) return timer;
    } @catch (NSException *exception) {}
    [timer invalidate];
    return nil;
}

// A refusal can return while AppKit is still running its modal termination
// loop. Apple events can reach the delegate directly.
// Wait for default mode even when there is no terminate: call on the stack.
- (NSTimer *)armUnwind {
    NSTimer *timer = [NSTimer timerWithTimeInterval:0 repeats:NO block:^(NSTimer *fired) {
        [self finishUnwind:fired];
    }];
    if (timer) [NSRunLoop.mainRunLoop addTimer:timer forMode:NSDefaultRunLoopMode];
    return timer;
}

- (void)awaitUnwind {
    @try {
        NSTimer *timer = [self armUnwind];
        if (timer.valid) {
            _unwind = timer;
            return;
        }
    } @catch (NSException *exception) {}
    NSLog(@"Pell could not observe termination unwind. Further quit requests remain blocked.");
}

- (void)finishUnwind:(NSTimer *)timer {
    if (!timer || timer != _unwind || ![self onMainThread]) return;
    [timer invalidate];
    _unwind = nil;
    if (_terminateDepth) {
        // Do not spin a zero-interval timer in a nested default-mode loop.
        _retryAfterReturn = YES;
        return;
    }
    _blocked = NO;
    RECORD_QUIT(PellUnwound);
    _callbacks.released();
}

- (void)fire:(NSTimer *)timer application:(NSApplication *)application {
    if (!timer || timer != _pending || _ticking) return;
    _ticking = YES;
    int32_t answer = _callbacks.tick();
    _ticking = NO;
    if (answer == 0) return;
    [timer invalidate];
    _pending = nil;
    if (answer == 1) _blocked = NO;
    RECORD_QUIT(answer == 1 ? PellYes : PellNo);
    [application replyToApplicationShouldTerminate:answer == 1];
    if (answer != 1) {
        RECORD_QUIT(PellReplyReturned);
        [self awaitUnwind];
    }
}

- (NSApplicationTerminateReply)shouldTerminate:(NSApplication *)application {
    if (![self onMainThread]) return NSTerminateCancel;
    if (_blocked) {
        RECORD_QUIT(PellDelegateCancelled);
        return NSTerminateCancel;
    }
    RECORD_QUIT(PellRequested);
    switch (_callbacks.start()) {
        case 0: return NSTerminateNow;
        case 1: break;
        default: return NSTerminateCancel;
    }
    _pending = [self arm:application];
    if (_pending) {
        _blocked = YES;
        RECORD_QUIT(PellLater);
        return NSTerminateLater;
    }
    // Rust clears its pending flag now and spawns the ordinary request.
    _callbacks.fallback();
    return NSTerminateCancel;
}

// GPUI implements this delegate method on each window class. It can
// return YES before reaching a registered callback when its app is borrowed.
- (PellInstallResult)wrapClose:(Class)target panel:(bool)panel {
    if (![self onMainThread]) return PellWrongThread;
    if (!target) return PellMissingClass;
    if (objc_getAssociatedObject(target, &closeGuardKey)) return PellAlreadyDefined;
    SEL selector = @selector(windowShouldClose:);
    if (!definedHere(target, selector)) return PellAdditionFailed;
    Method method = class_getInstanceMethod(target, selector);
    IMP original = method_getImplementation(method);
    if (!original) return PellAdditionFailed;
    IMP wrapper = imp_implementationWithBlock(^BOOL(id window, id sender) {
        if (![self onMainThread] || self->_callbacks.close(panel)) return NO;
        return ((BOOL (*)(id, SEL, id))original)(window, selector, sender);
    });
    if (!wrapper) return PellAdditionFailed;
    if (method_setImplementation(method, wrapper) != original) return PellAdditionFailed;
    objc_setAssociatedObject(target, &closeGuardKey, self, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return PellInstalled;
}

- (PellInstallResult)installOn:(Class)application delegate:(Class)delegate {
    if (![self onMainThread]) return PellWrongThread;
    if (!application || !delegate) return PellMissingClass;
    SEL should = @selector(applicationShouldTerminate:);
    SEL terminate = @selector(terminate:);
    Class parent = class_getSuperclass(application);
    Method inherited = class_getInstanceMethod(parent, terminate);
    if (!inherited) return PellAdditionFailed;
    if (definedHere(delegate, should) || definedHere(application, terminate))
        return PellAlreadyDefined;

    IMP decide = imp_implementationWithBlock(^NSApplicationTerminateReply(id receiver, NSApplication *app) {
        (void)receiver;
        return [self shouldTerminate:app];
    });
    // NSApplicationTerminateReply is NSUInteger on 64-bit macOS.
    PellInstallResult result = add_method(delegate, should, decide, "Q@:@");
    if (result != PellInstalled) return result;
    IMP forward = imp_implementationWithBlock(^(id app, id sender) {
        if (![self onMainThread]) return;
        if (self->_blocked) {
            RECORD_QUIT(PellSuppressed);
            return;
        }
        struct objc_super receiver = {app, parent};
        self->_terminateDepth++;
        @try {
            ((void (*)(struct objc_super *, SEL, id))objc_msgSendSuper)(&receiver, terminate, sender);
        } @finally {
            self->_terminateDepth--;
            RECORD_QUIT(PellTerminateReturned);
            if (!self->_terminateDepth && self->_retryAfterReturn) {
                self->_retryAfterReturn = NO;
                [self awaitUnwind];
            }
        }
    });
    return add_method(application, terminate, forward, method_getTypeEncoding(inherited));
}
@end

static int installedMethods(void) {
    Class app = objc_lookUpClass("GPUIApplication");
    Class delegate = objc_lookUpClass("GPUIApplicationDelegate");
    Class window = objc_lookUpClass("GPUIWindow");
    Class panel = objc_lookUpClass("GPUIPanel");
    if (!app || !delegate || !window || !panel ||
        !definedHere(window, @selector(windowShouldClose:)) ||
        !definedHere(panel, @selector(windowShouldClose:))) return -1;
    return definedHere(delegate, @selector(applicationShouldTerminate:)) |
           (definedHere(app, @selector(terminate:)) << 1) |
           ((objc_getAssociatedObject(window, &closeGuardKey) != nil) << 2) |
           ((objc_getAssociatedObject(panel, &closeGuardKey) != nil) << 3);
}

#ifdef PELL_NATIVE_CHECKS
int pell_quit_methods(void) { return installedMethods(); }
#endif

int pell_install_quit(int32_t (*start)(void), int32_t (*tick)(void), void (*fallback)(void),
                      bool (*closeWindow)(bool), void (*released)(void)) {
    @autoreleasepool {
        @try {
            PellQuitGuard *guard = [PellQuitGuard new];
            if (!guard) return PellAdditionFailed;
            guard.callbacks = (PellQuitCallbacks){start, tick, fallback, closeWindow, released};
            PellInstallResult result = [guard installOn:objc_lookUpClass("GPUIApplication")
                           delegate:objc_lookUpClass("GPUIApplicationDelegate")];
            if (result != PellInstalled) return result;
            result = [guard wrapClose:objc_lookUpClass("GPUIWindow") panel:false];
            if (result != PellInstalled) return result;
            result = [guard wrapClose:objc_lookUpClass("GPUIPanel") panel:true];
            if (result != PellInstalled) return result;
            // Verify both application methods and both wrappers in every build.
            return installedMethods() == 15 ? PellInstalled : PellAdditionFailed;
        } @catch (NSException *exception) {
            return PellAdditionFailed;
        }
    }
}
