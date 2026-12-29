#import <AppKit/AppKit.h>

typedef enum {
    PellInstalled = 0,
    PellMissingClass = 1,
    PellAlreadyDefined = 2,
    PellAdditionFailed = 3,
    PellWrongThread = 4,
} PellInstallResult;

PellInstallResult pell_add_focus(const char *name);
