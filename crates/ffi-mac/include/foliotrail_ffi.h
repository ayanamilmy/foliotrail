#ifndef FOLIOTRAIL_FFI_H
#define FOLIOTRAIL_FFI_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Opaque handle to a FolioTrail Rust core engine instance.
typedef struct FtEngine FtEngine;

/// Thread-safe callback invoked whenever the UI should fetch a fresh ViewModel snapshot
/// on the main AppKit thread (`DispatchQueue.main.async`).
typedef void (*FtInvalidateCallback)(void *user_data);

/// Creates a new FolioTrail engine initialized at `left_path_utf8` and `right_path_utf8`
/// (either may be NULL to use defaults: `$HOME` and virtual Volumes root).
/// Returns NULL on fatal initialization error.
FtEngine *ft_engine_new(
    const char *left_path_utf8,
    const char *right_path_utf8,
    FtInvalidateCallback on_invalidate,
    void *user_data
);

/// Stops all background tasks and frees the engine handle. Safe to call with NULL.
void ft_engine_free(FtEngine *engine);

/// Dispatches a JSON-encoded `FfiAction` into the deterministic `core-state` state machine
/// and executes any resulting async VFS/ops/search effects off the UI thread.
/// Returns `true` if parsed and dispatched cleanly.
bool ft_engine_dispatch_json(FtEngine *engine, const char *action_json_utf8);

/// Returns a newly allocated UTF-8 JSON snapshot of the immutable `ViewModel`.
/// Caller MUST free the returned pointer with `ft_string_free`.
char *ft_engine_view_model_json(FtEngine *engine);

/// Returns a delta-encoded UTF-8 JSON snapshot of the immutable `ViewModel`.
/// When `known_left_rev` / `known_right_rev` matches the engine's current pane row revision,
/// that pane omits `rows` (`null`) for sub-millisecond selection/focus updates on 100k+ folders.
/// Caller MUST free the returned pointer with `ft_string_free`.
char *ft_engine_view_model_delta_json(
    FtEngine *engine,
    uint64_t known_left_rev,
    uint64_t known_right_rev
);

/// Lists immediate subdirectories of `path_utf8` (local or archive) as JSON `[{"name","path"}]`
/// for breadcrumb sibling dropdown chevrons. Caller MUST free with `ft_string_free`.
char *ft_list_subdirs_json(const char *path_utf8);

/// Returns a newly allocated UTF-8 JSON snapshot of `ui-tokens` (`ThemeTokens`)
/// for Dark (`dark_mode == true`) or Light (`dark_mode == false`) mode.
/// Caller MUST free the returned pointer with `ft_string_free`.
char *ft_engine_theme_tokens_json(bool dark_mode);

/// Frees a C string previously returned by `ft_engine_*_json`. Safe to call with NULL.
void ft_string_free(char *ptr);

#ifdef __cplusplus
}
#endif

#endif /* FOLIOTRAIL_FFI_H */
