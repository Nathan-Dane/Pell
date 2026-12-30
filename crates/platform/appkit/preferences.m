#import <Foundation/Foundation.h>
#include <stdint.h>

#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 150000 && __has_include(<Accessibility/AXSettings.h>)
#import <Accessibility/AXSettings.h>
#define PELL_HAS_CARET_PREFERENCE 1
#endif

// Keep an unavailable preference distinct from an explicit NO.
int32_t pell_prefers_non_blinking_caret(void) {
#ifdef PELL_HAS_CARET_PREFERENCE
    if (@available(macOS 15.0, *)) {
        return AXPrefersNonBlinkingTextInsertionIndicator() ? 1 : 0;
    }
#endif
    return -1;
}
