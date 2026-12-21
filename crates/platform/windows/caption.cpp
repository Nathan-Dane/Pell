// No SDK types, owning handles or exceptions cross the Rust boundary.
#define NTDDI_VERSION 0x0A000010
#define NOMINMAX
#include <windows.h>
#include <appmodel.h>
#include <algorithm>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.UI.h>
#include <winrt/Microsoft.UI.Windowing.h>
#include <winrt/Microsoft.UI.Interop.h>

namespace {
using namespace winrt;
using namespace Microsoft::UI::Windowing;

// Only resolve an already-installed runtime for this process. Delay binding
// keeps the ordinary frame available on earlier Windows versions.
bool runtime() noexcept {
    const auto kernel = GetModuleHandleW(L"kernelbase.dll");
    if (!kernel) return false;
    const auto create = reinterpret_cast<decltype(&TryCreatePackageDependency)>(
        GetProcAddress(kernel, "TryCreatePackageDependency"));
    const auto add = reinterpret_cast<decltype(&AddPackageDependency)>(
        GetProcAddress(kernel, "AddPackageDependency"));
    if (!create || !add) return false;
    PWSTR id = nullptr;
    if (FAILED(create(nullptr, L"Microsoft.WindowsAppRuntime.1.8_8wekyb3d8bbwe", {},
            PackageDependencyProcessorArchitectures_X64, PackageDependencyLifetimeKind_Process,
            nullptr, CreatePackageDependencyOptions_None, &id))) return false;
    PACKAGEDEPENDENCY_CONTEXT context{};
    const auto result = add(id, 0, AddPackageDependencyOptions_None, &context, nullptr);
    HeapFree(GetProcessHeap(), 0, id);
    return SUCCEEDED(result);
}

struct Metrics { int right, height; };

struct Band {
    int top, bottom;
    int leading_start, leading_end;
    int gap_start, gap_end;
    int trailing_start, trailing_end;
};
}

// Native rectangles exclude the entire button cluster and each island.
// GPUI remains responsible for all client hits in those holes.
extern "C" Metrics pell_caption(INT_PTR handle, Band band) noexcept {
    const HWND hwnd = reinterpret_cast<HWND>(handle);
    if (GetWindowThreadProcessId(hwnd, nullptr) != GetCurrentThreadId()
        || band.top <= 0 || band.bottom <= band.top
        || band.leading_start < 0 || band.leading_end < band.leading_start
        || band.trailing_start < 0 || band.trailing_end < band.trailing_start) return {};
    static const bool available = runtime();
    if (!available) return {};
    AppWindowTitleBar bar{nullptr};
    try {
        // AppWindow wraps the HWND on GPUI's existing UI thread. We do
        // not create a second dispatcher or own a separate message loop.
        if (!AppWindowTitleBar::IsCustomizationSupported()) return {};
        auto app = AppWindow::GetFromWindowId(Microsoft::UI::GetWindowIdFromWindow(hwnd));
        if (!app) return {};
        bar = app.TitleBar();
        if (!bar.ExtendsContentIntoTitleBar()) {
            bar.ExtendsContentIntoTitleBar(true);
            // Otherwise the system icon claims the leading New target.
            bar.IconShowOptions(IconShowOptions::HideIconAndSystemMenu);
            bar.ButtonBackgroundColor(Windows::UI::Color{0,0,0,0});
            bar.ButtonInactiveBackgroundColor(Windows::UI::Color{0,0,0,0});
        }
        Metrics bounds{bar.RightInset(),bar.Height()};
        RECT client{};
        if (!GetClientRect(hwnd,&client) || bounds.right <= 0 || bounds.height <= 0
            || bounds.right >= client.right || bar.LeftInset() != 0) {
            bar.ResetToDefault();
            return {};
        }
        const int right = client.right - bounds.right;
        if (band.trailing_end >= right || band.leading_end >= right - band.trailing_end) {
            bar.ResetToDefault();
            return {};
        }
        Windows::Graphics::RectInt32 regions[6];
        int count = 0;
        auto add = [&](int x, int y, int end, int bottom) {
            if (end > x && bottom > y)
                regions[count++] = {x, y, end - x, bottom - y};
        };
        add(0, 0, right, band.top);
        add(0, band.top, band.leading_start, band.bottom);
        if (band.gap_start >= band.leading_start && band.gap_end <= band.leading_end)
            add(band.gap_start, band.top, band.gap_end, band.bottom);
        add(band.leading_end, band.top, right - band.trailing_end, band.bottom);
        add(right - band.trailing_start, band.top, right, band.bottom);
        add(right, bounds.height, client.right, band.bottom);
        bar.SetDragRectangles({regions, regions + count});
        return bounds;
    } catch (...) {
        try { if (bar) bar.ResetToDefault(); } catch (...) {}
        return {};
    }
}
