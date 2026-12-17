#import <AppKit/AppKit.h>
#include "text.h"
#include <string.h>

Text pell_text(intptr_t owner, int32_t limit, Text input) {
    (void)owner;
    Text result = {failed};
    if (limit < 0 || limit > capacity || input.len < 0 || input.len > limit) return result;
    @autoreleasepool {
        @try {
            NSPasteboard *board = [NSPasteboard generalPasteboard];
            NSInteger generation = board.changeCount;
            if (input.len) {
                NSString *text = [[NSString alloc] initWithBytes:input.data length:input.len encoding:NSUTF8StringEncoding];
                if (!text || memchr(input.data, 0, input.len)) return result;
                generation = [board clearContents];
                if (![board setString:text forType:NSPasteboardTypeString]) return result;
            }
            if (board.changeCount != generation) return result;
            NSArray<NSPasteboardItem *> *items = board.pasteboardItems;
            if (items.count != 1) return result;
            NSPasteboardItem *item = items.firstObject;
            if (![item.types containsObject:NSPasteboardTypeString] ||
                [item.types containsObject:NSPasteboardTypeFileURL] ||
                [item.types containsObject:NSPasteboardTypePNG] ||
                [item.types containsObject:NSPasteboardTypeTIFF]) return result;
            if (board.changeCount != generation) return result;
            NSData *data = [item dataForType:NSPasteboardTypeString];
            if (!data || board.changeCount != generation) return result;
            if (data.length > (NSUInteger)limit) {
                result.len = too_large;
                return result;
            }
            [data getBytes:result.data length:data.length];
            result.len = (int32_t)data.length;
        } @catch (NSException *exception) {
            result.len = failed;
        }
    }
    return result;
}
