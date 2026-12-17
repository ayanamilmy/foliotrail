#ifndef FOLIOTRAIL_FFI_H
#define FOLIOTRAIL_FFI_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FtEngine FtEngine;
typedef void (*FtInvalidateCallback)(void *user_data);

FtEngine *ft_engine_new(
    const char *left_path_utf8,
    const char *right_path_utf8,
    FtInvalidateCallback on_invalidate,
    void *user_data
);

void ft_engine_free(FtEngine *engine);
bool ft_engine_dispatch_json(FtEngine *engine, const char *action_json_utf8);
char *ft_engine_view_model_json(FtEngine *engine);
char *ft_engine_theme_tokens_json(bool dark_mode);
void ft_string_free(char *ptr);

#ifdef __cplusplus
}
#endif

#endif /* FOLIOTRAIL_FFI_H */
