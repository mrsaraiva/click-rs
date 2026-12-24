#include <stdint.h>

#if defined(_MSC_VER)
#define GO_CLICK_THREAD_LOCAL __declspec(thread)
#else
#define GO_CLICK_THREAD_LOCAL _Thread_local
#endif

static GO_CLICK_THREAD_LOCAL uint32_t go_click_callback_depth = 0;

void go_click_callback_scope_enter(void) {
    go_click_callback_depth++;
}

void go_click_callback_scope_leave(void) {
    if (go_click_callback_depth != 0) {
        go_click_callback_depth--;
    }
}

uint8_t go_click_in_callback_scope(void) {
    return go_click_callback_depth != 0;
}
