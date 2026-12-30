#ifndef YORU_TITLES_H
#define YORU_TITLES_H

#include <stdint.h>

typedef struct yt_titles yt_titles;

typedef struct yt_shape {
    const uint8_t *cover;
    int32_t stride;
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
    uint32_t color;
} yt_shape;

typedef struct yt_style {
    const char *name;
    double size;
    double outline;
    double shadow;
    uint32_t color;
    uint32_t outline_color;
    uint32_t back_color;
    int32_t border;
    int32_t margin_v;
    int32_t alignment;
} yt_style;

yt_titles *yt_new(int outlines, int megabytes);
void yt_free(yt_titles *titles);

void yt_add_font(yt_titles *titles, const char *name, const uint8_t *data, int32_t size);
void yt_load_fonts(yt_titles *titles, const char *family);

int yt_start(yt_titles *titles, const uint8_t *header, int32_t size, int fonts, int plain);
int32_t yt_lines(const yt_titles *titles);
int32_t yt_colors(const yt_titles *titles);
void yt_line(yt_titles *titles, const uint8_t *text, int32_t size, int64_t start, int64_t lasts);
void yt_room(yt_titles *titles, int32_t width, int32_t height, int32_t from_width, int32_t from_height);

int32_t yt_styles(const yt_titles *titles);
int yt_style_at(const yt_titles *titles, int32_t index, yt_style *out);
void yt_restyle(yt_titles *titles, int32_t index, const yt_style *look);
void yt_settle(yt_titles *titles);

int yt_draw(yt_titles *titles, int64_t at);
int yt_next(yt_titles *titles, yt_shape *out);

#endif
