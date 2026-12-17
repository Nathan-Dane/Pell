#define NOMINMAX
#include <windows.h>
#include "text.h"
#include <cstring>

namespace {
Text read_text(int limit) noexcept {
    Text result{failed};
    if (!IsClipboardFormatAvailable(CF_UNICODETEXT) ||
        IsClipboardFormatAvailable(CF_HDROP) || IsClipboardFormatAvailable(CF_BITMAP) ||
        IsClipboardFormatAvailable(CF_DIB) || IsClipboardFormatAvailable(CF_DIBV5)) return result;

    const auto handle = GetClipboardData(CF_UNICODETEXT);
    if (!handle) return result;
    const auto size = GlobalSize(handle);
    // GlobalSize can include allocator rounding. Never scan past the text budget.
    if (size > (capacity + 1) * sizeof(wchar_t) + 64) return Text{too_large};
    const auto text = static_cast<const wchar_t*>(GlobalLock(handle));
    if (!text) return result;
    const auto count = size / sizeof(wchar_t);
    size_t units = 0;
    while (units < count && units <= static_cast<size_t>(limit) && text[units]) ++units;
    if (units > static_cast<size_t>(limit)) {
        result.len = too_large;
    } else if (units && units < count) {
        const auto n = static_cast<int>(units);
        const int bytes = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, text, n, nullptr, 0, nullptr, nullptr);
        if (bytes > limit) result.len = too_large;
        else if (bytes > 0) result.len = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS,
            text, n, result.data, bytes, nullptr, nullptr);
    }
    GlobalUnlock(handle);
    return result;
}

HGLOBAL prepare(const Text& input) noexcept {
    const auto units = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, input.data, input.len, nullptr, 0);
    if (units <= 0 || std::memchr(input.data, 0, input.len)) return nullptr;
    auto handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, (units + 1) * sizeof(wchar_t));
    if (!handle) return nullptr;
    auto text = static_cast<wchar_t*>(GlobalLock(handle));
    const bool ready = text && MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS,
        input.data, input.len, text, units) == units;
    if (text) GlobalUnlock(handle);
    if (ready) return handle;
    GlobalFree(handle);
    return nullptr;
}
}

extern "C" Text pell_text(intptr_t owner, int32_t limit, Text input) noexcept {
    const HWND window = reinterpret_cast<HWND>(owner);
    DWORD pid = 0;
    if (!GetWindowThreadProcessId(window, &pid) || pid != GetCurrentProcessId() ||
        limit < 0 || limit > capacity || input.len < 0 || input.len > limit) return Text{failed};

    // Allocate and convert before taking ownership. Publication and readback
    // share one lock. A failed write must never fall back to reading old text.
    auto data = input.len ? prepare(input) : nullptr;
    if (input.len && !data) return Text{failed};
    Text result{failed};
    if (OpenClipboard(window)) {
        if (!data || (EmptyClipboard() && SetClipboardData(CF_UNICODETEXT, data))) {
            data = nullptr; // Ownership transferred to Windows.
            result = read_text(limit);
        }
        if (!CloseClipboard()) result.len = failed;
    }
    if (data) GlobalFree(data);
    return result;
}
