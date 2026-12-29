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
