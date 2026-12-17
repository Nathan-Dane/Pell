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

// A drag width also clears the smaller leading New island. Only the
// trailing side needs the full document identity clearance.
constexpr int drag_left(int client, int right, int width, int clearance) {
    const int room = client - right;
    if (width > room / 2 || clearance > room - 2 * width) return -1;
    return std::min((client - width) / 2, room - clearance - width);
}

static_assert(drag_left(430, 138, 80, 109) == 103);
static_assert(drag_left(740, 138, 80, 113) == 330);
static_assert(drag_left(400, 138, 80, 109) == -1);
}

// The OS owns the buttons and all nonclient input. The supplied dimensions
// describe only the permitted drag area and document action clearance.
extern "C" Metrics pell_caption(INT_PTR handle, int width, int height, int clearance) noexcept {
    const HWND hwnd = reinterpret_cast<HWND>(handle);
    if (GetWindowThreadProcessId(hwnd, nullptr) != GetCurrentThreadId()
        || width <= 0 || height <= 0 || clearance <= 0) return {};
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
        const int left = drag_left(client.right, bounds.right, width, clearance);
        if (left < 0) {
            bar.ResetToDefault();
            return {};
        }
        Windows::Graphics::RectInt32 drag{left,0,width,std::min(height,bounds.height)};
        bar.SetDragRectangles({drag});
        return bounds;
    } catch (...) {
        try { if (bar) bar.ResetToDefault(); } catch (...) {}
        return {};
    }
}
