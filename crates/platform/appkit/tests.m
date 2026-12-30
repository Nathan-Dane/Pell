#import "focus.h"

// NSObject stand-ins keep the test independent of NSApplication and the display.
@interface PellTestView : NSObject
@property(strong) id answer;
@end
@implementation PellTestView
- (id)accessibilityFocusedUIElement { return self.answer; }
@end

@interface PellTestParent : NSObject
@property(strong) PellTestView *contentView;
@end
@implementation PellTestParent
- (id)accessibilityFocusedUIElement { return self; }
@end

@interface PellTestWindow : PellTestParent
@end
@implementation PellTestWindow
@end

@interface PellTestChild : PellTestWindow
@end
@implementation PellTestChild
@end

int pell_test_focus(void) {
    @autoreleasepool {
        @try {
            PellTestChild *window = [PellTestChild new];
            if (pell_add_focus("PellMissingWindow") != PellMissingClass) return 1;
            if (pell_add_focus("PellTestWindow") != PellInstalled) return 2;
            if (pell_add_focus("PellTestWindow") != PellAlreadyDefined) return 3;
            if (window.accessibilityFocusedUIElement != window) return 4;
            window.contentView = [PellTestView new];
            if (window.accessibilityFocusedUIElement != window) return 5;
            NSObject *button = [NSObject new];
            window.contentView.answer = button;
            if (window.accessibilityFocusedUIElement != button) return 6;
            return 0;
        } @catch (NSException *exception) {
            return 7;
        }
    }
}

#import "quit.h"

@interface PellQuitParent : NSObject
@property int forwards;
@property int replies;
@property BOOL answer;
@property(copy) void (^duringTerminate)(void);
@end
@implementation PellQuitParent
- (void)terminate:(id)sender {
    self.forwards++;
    void (^action)(void) = self.duringTerminate;
    self.duringTerminate = nil;
    if (action) action();
}
- (void)replyToApplicationShouldTerminate:(BOOL)answer {
    self.replies++;
    self.answer = answer;
}
@end
@interface PellQuitApp : PellQuitParent
@end
@implementation PellQuitApp
@end
@interface PellQuitDelegate : NSObject <NSApplicationDelegate>
@end
@implementation PellQuitDelegate
@end

@interface PellCloseWindow : NSObject
@property int forwards;
- (BOOL)windowShouldClose:(id)sender;
@end
@implementation PellCloseWindow
- (BOOL)windowShouldClose:(id)sender { self.forwards++; return sender == self; }
@end
@interface PellClosePanel : PellCloseWindow
@end
@implementation PellClosePanel
- (BOOL)windowShouldClose:(id)sender { self.forwards++; return sender != self; }
@end
@interface PellInheritedClose : PellCloseWindow
@end
@implementation PellInheritedClose
@end

@interface PellTestGuard : PellQuitGuard
@property BOOL main;
@property BOOL fail;
@property(strong) NSTimer *timer;
@property(strong) NSTimer *unwind;
@property BOOL failUnwind;
@end
@implementation PellTestGuard
- (BOOL)onMainThread { return self.main; }
- (NSTimer *)armUnwind {
    if (self.failUnwind) return nil;
    __weak PellTestGuard *weakGuard = self;
    self.unwind = [NSTimer timerWithTimeInterval:0 repeats:NO block:^(NSTimer *timer) {
        [weakGuard finishUnwind:timer];
    }];
    return self.unwind;
}
- (NSTimer *)arm:(NSApplication *)application {
    if (self.fail) return nil;
    self.timer = [NSTimer timerWithTimeInterval:1 repeats:YES block:^(NSTimer *timer) { (void)timer; }];
    return self.timer;
}
@end

static bool guarded;
static int closeCalls;
static bool closeWindow(bool panel) {
    ++closeCalls;
    return guarded && !panel;
}
static int starts, decision, fallbacks, ticks, releases;
static void releasedQuit(void) { ++releases; }
static PellTestGuard *fixture;
static NSApplication *sender;
static int32_t startQuit(void) { return starts; }
static void fallbackQuit(void) { ++fallbacks; }
static int32_t tickQuit(void) {
    if (++ticks == 1) [fixture fire:fixture.timer application:sender];
    return decision;
}

int pell_test_quit(void) {
    @autoreleasepool {
        @try {
            fixture = [PellTestGuard new];
            fixture.callbacks = (PellQuitCallbacks){startQuit, tickQuit, fallbackQuit, closeWindow, releasedQuit};
            Class app = PellQuitApp.class, delegate = PellQuitDelegate.class;
            if ([fixture installOn:app delegate:delegate] != PellWrongThread) return 1;
            fixture.main = YES;
            if ([fixture installOn:Nil delegate:delegate] != PellMissingClass) return 2;
            if ([fixture installOn:app delegate:Nil] != PellMissingClass) return 3;
            if ([fixture installOn:NSObject.class delegate:delegate] != PellAdditionFailed) return 4;
            if ([fixture installOn:app delegate:delegate] != PellInstalled) return 5;
            if ([fixture installOn:app delegate:delegate] != PellAlreadyDefined) return 6;
            if ([fixture wrapClose:Nil panel:false] != PellMissingClass) return 20;
            if ([fixture wrapClose:PellInheritedClose.class panel:false] != PellAdditionFailed) return 21;
            if ([fixture wrapClose:PellCloseWindow.class panel:false] != PellInstalled) return 22;
            if ([fixture wrapClose:PellClosePanel.class panel:true] != PellInstalled) return 23;
            if ([fixture wrapClose:PellCloseWindow.class panel:false] != PellAlreadyDefined) return 24;
            PellCloseWindow *window = [PellCloseWindow new];
            PellClosePanel *panel = [PellClosePanel new];
            if (![window windowShouldClose:window] || window.forwards != 1) return 25;
            guarded = true;
            if ([window windowShouldClose:window] || window.forwards != 1 || closeCalls != 2) return 26;
            if (![panel windowShouldClose:window] || panel.forwards != 1) return 27;
            fixture.main = NO;
            if ([window windowShouldClose:window] || window.forwards != 1 || closeCalls != 3) return 28;
            fixture.main = YES;
            PellQuitApp *windowApp = [PellQuitApp new];
            sender = (NSApplication *)(id)windowApp;
            id<NSApplicationDelegate> owner = [PellQuitDelegate new];
            if ([owner applicationShouldTerminate:sender] != NSTerminateNow) return 7;
            starts = 1;
            fixture.main = NO;
            if ([owner applicationShouldTerminate:sender] != NSTerminateCancel) return 8;
            fixture.main = YES;
            fixture.fail = YES;
            if ([owner applicationShouldTerminate:sender] != NSTerminateCancel || fallbacks != 1) return 9;
            fixture.fail = NO;
            if ([owner applicationShouldTerminate:sender] != NSTerminateLater) return 10;
            if ([owner applicationShouldTerminate:sender] != NSTerminateCancel) return 11;
            if ([window windowShouldClose:window] || window.forwards != 1) return 29;
            [windowApp terminate:nil];
            if (windowApp.forwards) return 12;
            NSTimer *old = fixture.timer;
            [fixture fire:old application:sender];
            if (ticks != 1 || windowApp.replies) return 13;
            decision = -1;
            [fixture fire:old application:sender];
            [fixture fire:old application:sender];
            if (old.valid || windowApp.replies != 1 || windowApp.answer) return 14;
            [windowApp terminate:nil];
            if (windowApp.forwards || releases || !fixture.unwind.valid) return 15;
            if ([owner applicationShouldTerminate:sender] != NSTerminateCancel) return 30;
            int calls = closeCalls;
            if ([window windowShouldClose:window] || closeCalls != calls + 1) return 31;
            NSTimer *first = fixture.unwind;
            [first fire];
            [fixture finishUnwind:first];
            if (releases != 1 || first.valid) return 32;

            // A nested default-mode loop can fire before terminate: returns.
            __block NSTimer *early = nil;
            __block BOOL later = NO;
            windowApp.duringTerminate = ^{
                later = [owner applicationShouldTerminate:sender] == NSTerminateLater;
                [fixture fire:fixture.timer application:sender];
                early = fixture.unwind;
                [early fire];
                [sender terminate:nil];
            };
            [windowApp terminate:nil];
            if (!later || windowApp.forwards != 1 || releases != 1 || early.valid ||
                !fixture.unwind.valid || fixture.unwind == early) return 33;
            [fixture finishUnwind:first];
            [fixture finishUnwind:early];
            if ([owner applicationShouldTerminate:sender] != NSTerminateCancel) return 34;
            [fixture.unwind fire];
            if (releases != 2 || windowApp.replies != 2 || windowApp.answer) return 35;
            if ([owner applicationShouldTerminate:sender] != NSTerminateLater) return 16;
            decision = 1;
            [fixture fire:old application:sender];
            if (windowApp.replies != 2) return 17;
            [fixture fire:fixture.timer application:sender];
            if (windowApp.replies != 3 || !windowApp.answer || fixture.timer.valid || releases != 2) return 18;

            // A failed observation leaves both termination entry points blocked.
            fixture.failUnwind = YES;
            decision = -1;
            if ([owner applicationShouldTerminate:sender] != NSTerminateLater) return 36;
            [fixture fire:fixture.timer application:sender];
            [fixture finishUnwind:first];
            [windowApp terminate:nil];
            if (windowApp.forwards != 1 || windowApp.replies != 4 || releases != 2 ||
                [owner applicationShouldTerminate:sender] != NSTerminateCancel) return 37;
            return 0;
        } @catch (NSException *exception) {
            return 19;
        }
    }
}

#ifdef PELL_NATIVE_CHECKS
#import <CoreServices/CoreServices.h>
#include <unistd.h>

static int32_t lastReply;
int32_t pell_test_quit_reply(void) {
    return NSThread.isMainThread ? lastReply : 0;
}

static bool recordQuit(uint32_t (*depth)(void)) {
    static id monitor;
    if (monitor) return true;
    __block NSUInteger attempt = 0;
    __block NSTimeInterval start = 0;
    pell_observe_quit(^(PellQuitEvent event) {
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        if (event == PellRequested) {
            start = now;
        } else if (event == PellLater) {
            lastReply = 0;
            fprintf(stderr, "Later attempt=%lu\n", (unsigned long)++attempt);
        } else if (event == PellSuppressed) {
            fprintf(stderr, "Suppressed terminate attempt=%lu after_no=%d\n",
                    (unsigned long)attempt, lastReply == -1);
        } else if (event == PellDelegateCancelled) {
            fprintf(stderr, "Cancelled delegate attempt=%lu after_no=%d\n",
                    (unsigned long)attempt, lastReply == -1);
        } else if (event == PellReplyReturned) {
            fprintf(stderr, "Refusal returned attempt=%lu\n", (unsigned long)attempt);
        } else if (event == PellTerminateReturned) {
            fprintf(stderr, "Terminate returned attempt=%lu\n", (unsigned long)attempt);
        } else if (event == PellUnwound) {
            fprintf(stderr, "Unwound attempt=%lu default_mode=%d\n", (unsigned long)attempt,
                    [NSRunLoop.currentRunLoop.currentMode isEqual:NSDefaultRunLoopMode]);
        } else {
            lastReply = event == PellYes ? 1 : -1;
            fprintf(stderr, "Reply attempt=%lu yes=%d borrow_depth=%u elapsed_ms=%.3f\n",
                    (unsigned long)attempt, lastReply == 1, depth(), (now - start) * 1000);
        }
        fflush(stderr);
    });
    NSEventMask input = NSEventMaskKeyDown | NSEventMaskKeyUp | NSEventMaskFlagsChanged |
        NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown | NSEventMaskOtherMouseDown |
        NSEventMaskScrollWheel | NSEventMaskLeftMouseUp | NSEventMaskRightMouseUp |
        NSEventMaskOtherMouseUp | NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged |
        NSEventMaskRightMouseDragged | NSEventMaskOtherMouseDragged;
    monitor = [NSEvent addLocalMonitorForEventsMatchingMask:input handler:^NSEvent *(NSEvent *event) {
        fprintf(stderr, "Input after_yes=%d\n", lastReply == 1);
        return event;
    }];
    return monitor != nil;
}

// The launcher execs the isolated bundle with its own PID and canonical
// executable path. Never resolve a target from a bundle identifier.
bool pell_send_test_quit(uint32_t (*depth)(void)) {
    @autoreleasepool {
        @try {
            if (!NSThread.isMainThread) return false;
            NSDictionary *env = NSProcessInfo.processInfo.environment;
            NSString *path = env[@"PELL_QUIT_TEST_EXECUTABLE"];
            NSString *identifier = @"dev.pell.tests.quit";
            NSRunningApplication *app = NSRunningApplication.currentApplication;
            NSBundle *bundle = NSBundle.mainBundle;
            if ([env[@"PELL_QUIT_TEST_PID"] longLongValue] != getpid() ||
                app.processIdentifier != getpid() ||
                ![app.bundleIdentifier isEqualToString:identifier] ||
                ![bundle.bundleIdentifier isEqualToString:identifier] ||
                ![app.executableURL.path isEqualToString:path] ||
                ![bundle.executableURL.path isEqualToString:path] ||
                ![app.bundleURL.path isEqualToString:bundle.bundlePath] ||
                ![path hasSuffix:@"/PellQuitCheck.app/Contents/MacOS/PellQuitCheck"]) return false;
            NSAppleEventDescriptor *target =
                [NSAppleEventDescriptor descriptorWithProcessIdentifier:getpid()];
            if (!target) return false;
            NSAppleEventDescriptor *event = [NSAppleEventDescriptor
                appleEventWithEventClass:kCoreEventClass eventID:kAEQuitApplication
                targetDescriptor:target returnID:kAutoGenerateReturnID transactionID:kAnyTransactionID];
            if (!event) return false;
            if (!recordQuit(depth)) return false;
            NSError *error = nil;
            [event sendEventWithOptions:NSAppleEventSendNoReply | NSAppleEventSendNeverInteract |
                NSAppleEventSendDontRecord timeout:1 error:&error];
            fprintf(stderr, "Quit send returned error=%d\n", error != nil);
            return !error;
        } @catch (NSException *exception) {
            return false;
        }
    }
}
#endif
