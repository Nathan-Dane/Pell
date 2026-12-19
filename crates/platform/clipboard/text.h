#include <stdint.h>

enum { capacity = 128 * 1024, failed = -1, too_large = -2 };
typedef struct {
    int32_t len;
    char data[capacity];
} Text;
