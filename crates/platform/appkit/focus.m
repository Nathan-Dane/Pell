#import "focus.h"
#include <stdbool.h>
#import <objc/message.h>
#import <objc/runtime.h>

// class_addMethod permits inherited methods and never replaces an existing one.
static PellInstallResult add_method(Class target, SEL selector, IMP implementation,
                                    const char *encoding) {
    if (class_addMethod(target, selector, implementation, encoding)) return PellInstalled;
    Method existing = class_getInstanceMethod(target, selector);
    if (existing && existing != class_getInstanceMethod(class_getSuperclass(target), selector))
        return PellAlreadyDefined;
    return PellAdditionFailed;
}

PellInstallResult pell_add_focus(const char *name) {
    Class target = objc_lookUpClass(name);
    if (!target) return PellMissingClass;
    Class parent = class_getSuperclass(target);
    SEL focus = @selector(accessibilityFocusedUIElement);
    Method inherited = class_getInstanceMethod(parent, focus);
    if (!inherited) return PellAdditionFailed;

    // Start super lookup above the installing class even on a derived instance.
    IMP forward = imp_implementationWithBlock(^id(NSWindow *window) {
        id element = window.contentView.accessibilityFocusedUIElement;
        if (element) return element;
        struct objc_super receiver = {window, parent};
        return ((id (*)(struct objc_super *, SEL))objc_msgSendSuper)(&receiver, focus);
    });
    if (!forward) return PellAdditionFailed;
    PellInstallResult result = add_method(target, focus, forward, method_getTypeEncoding(inherited));
    if (result != PellInstalled) imp_removeBlock(forward);
    return result;
}

int pell_install_focus(bool panel) {
    @autoreleasepool {
        @try {
            if (![NSThread isMainThread]) return PellWrongThread;
            return pell_add_focus(panel ? "GPUIPanel" : "GPUIWindow");
        } @catch (NSException *exception) {
            return PellAdditionFailed;
        }
    }
}
