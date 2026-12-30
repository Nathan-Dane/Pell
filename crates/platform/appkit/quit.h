#import "focus.h"
#include <stdbool.h>

typedef struct {
    int32_t (*start)(void); // -1 cancel, 0 unguarded, 1 guarded
    int32_t (*tick)(void);  // 0 wait, 1 yes, otherwise no
    void (*fallback)(void);
    bool (*close)(bool panel);
    void (*released)(void); // once after a refusal has unwound
} PellQuitCallbacks;

// One instance retained by the installed methods. Tests install on
// stand-ins and drive the same timer body without starting NSApplication.
@interface PellQuitGuard : NSObject
@property PellQuitCallbacks callbacks;
- (PellInstallResult)installOn:(Class)application delegate:(Class)delegate;
- (PellInstallResult)wrapClose:(Class)target panel:(bool)panel;
- (NSTimer *)arm:(NSApplication *)application;
- (void)fire:(NSTimer *)timer application:(NSApplication *)application;
- (NSTimer *)armUnwind;
- (void)finishUnwind:(NSTimer *)timer;
- (BOOL)onMainThread;
@end

#ifdef PELL_NATIVE_CHECKS
// The isolated native check observes the actual reply boundary, including
// replies that end the process before returning to Rust.
typedef enum {
    PellRequested, PellLater, PellSuppressed, PellYes, PellNo,
    PellDelegateCancelled, PellReplyReturned, PellTerminateReturned, PellUnwound
} PellQuitEvent;
void pell_observe_quit(void (^observer)(PellQuitEvent));
#endif
