#ifndef YORU_PHONE_FILM_H
#define YORU_PHONE_FILM_H

#include "../../desktop/native/av.h"

#define YP_OTHER 0
#define YP_H264 1
#define YP_HEVC 2
#define YP_AV1 3
#define YP_VP9 4

typedef struct yp_feed yp_feed;

typedef struct yp_shape {
    int32_t kind;
    int32_t width;
    int32_t height;
    int32_t shown_width;
    int32_t shown_height;
    int32_t depth;
    int32_t subsampled;
    int32_t dolby_only;
    int32_t bt2020;
    int32_t transfer;
    int32_t full_range;
    double rate;
} yp_shape;

typedef struct yp_piece {
    const uint8_t *bytes;
    int32_t size;
    int32_t key;
    double at;
} yp_piece;

int yp_shape_of(yv_media *media, int index, yp_shape *out);
int yp_name(const yv_media *media, char *out, int room);

int yp_feed_new(yp_feed **out, const yv_media *media, int index, char *why, int room);
void yp_feed_free(yp_feed *feed);
void yp_feed_flush(yp_feed *feed);
void yp_feed_setup(const yp_feed *feed, const uint8_t **bytes, int32_t *size);
int yp_feed_send(yp_feed *feed, yv_packet *packet);
int yp_feed_next(yp_feed *feed, yp_piece *out);

#endif
