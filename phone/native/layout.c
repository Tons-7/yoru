#include <stddef.h>

#include "film.h"

#define SIZE(type, size) _Static_assert(sizeof(type) == (size), #type " changed: fix phone/src/film/av.rs too")
#define PLACE(type, name, place, kind) \
    _Static_assert( \
        offsetof(type, name) == (place) && _Generic(&((type *)0)->name, kind *: 1, default: 0), \
        #type "." #name " changed: fix phone/src/film/av.rs too" \
    )

typedef char letters_16[16];
typedef char letters_32[32];
typedef char letters_128[128];
typedef const char *words;
typedef const uint8_t *bytes;

SIZE(yv_stream, 208);
PLACE(yv_stream, kind, 0, int32_t);
PLACE(yv_stream, width, 4, int32_t);
PLACE(yv_stream, height, 8, int32_t);
PLACE(yv_stream, channels, 12, int32_t);
PLACE(yv_stream, chosen, 16, int32_t);
PLACE(yv_stream, forced, 20, int32_t);
PLACE(yv_stream, rate, 24, double);
PLACE(yv_stream, codec, 32, letters_32);
PLACE(yv_stream, language, 64, letters_16);
PLACE(yv_stream, title, 80, letters_128);

SIZE(yv_file, 32);
PLACE(yv_file, name, 0, words);
PLACE(yv_file, type, 8, words);
PLACE(yv_file, bytes, 16, bytes);
PLACE(yv_file, size, 24, int32_t);

SIZE(yv_script, 24);
PLACE(yv_script, header, 0, bytes);
PLACE(yv_script, size, 8, int32_t);
PLACE(yv_script, own_order, 12, int32_t);
PLACE(yv_script, pictures, 16, int32_t);

SIZE(yv_shown, 32);
PLACE(yv_shown, at, 0, double);
PLACE(yv_shown, lasts, 8, double);
PLACE(yv_shown, width, 16, int32_t);
PLACE(yv_shown, height, 20, int32_t);
PLACE(yv_shown, parts, 24, int32_t);

SIZE(yv_part, 24);
PLACE(yv_part, text, 0, words);
PLACE(yv_part, x, 8, int32_t);
PLACE(yv_part, y, 12, int32_t);
PLACE(yv_part, width, 16, int32_t);
PLACE(yv_part, height, 20, int32_t);

SIZE(yp_shape, 56);
PLACE(yp_shape, kind, 0, int32_t);
PLACE(yp_shape, width, 4, int32_t);
PLACE(yp_shape, height, 8, int32_t);
PLACE(yp_shape, shown_width, 12, int32_t);
PLACE(yp_shape, shown_height, 16, int32_t);
PLACE(yp_shape, depth, 20, int32_t);
PLACE(yp_shape, subsampled, 24, int32_t);
PLACE(yp_shape, dolby_only, 28, int32_t);
PLACE(yp_shape, bt2020, 32, int32_t);
PLACE(yp_shape, transfer, 36, int32_t);
PLACE(yp_shape, full_range, 40, int32_t);
PLACE(yp_shape, rate, 48, double);

SIZE(yp_piece, 24);
PLACE(yp_piece, bytes, 0, bytes);
PLACE(yp_piece, size, 8, int32_t);
PLACE(yp_piece, key, 12, int32_t);
PLACE(yp_piece, at, 16, double);

SIZE(yp_paper, 24);
_Static_assert(offsetof(yp_paper, stride) == 8 && offsetof(yp_paper, width) == 12 && offsetof(yp_paper, height) == 16,
               "yp_paper changed: fix phone/src/film/own.rs too");

_Static_assert(YV_OK == 0 && YV_WAIT == 1 && YV_END == 2, "the answers changed: fix phone/src/film/av.rs too");

int yv_versions(int32_t *, int32_t *, int32_t *);
int yv_open(yv_media **, const char *, const char *, volatile int32_t *, char *, int);
void yv_close(yv_media *);
double yv_length(const yv_media *);
int yv_streams(const yv_media *);
int yv_describe(const yv_media *, int, yv_stream *);
void yv_use(yv_media *, int, int);
int yv_read(yv_media *, yv_packet **, int *, char *, int);
int yv_seek(yv_media *, double, char *, int);
void yv_packet_free(yv_packet *);
int yv_decoder_new(yv_decoder **, yv_media *, int, void *, char *, int);
void yv_decoder_free(yv_decoder *);
int yv_send(yv_decoder *, const yv_packet *);
int yv_receive(yv_decoder *, yv_frame **);
void yv_flush(yv_decoder *);
double yv_frame_at(const yv_decoder *, const yv_frame *);
void yv_frame_free(yv_frame *);
yv_sound *yv_sound_new(int);
void yv_sound_free(yv_sound *);
void yv_sound_clear(yv_sound *);
int yv_sound_room(yv_sound *, const yv_frame *);
int yv_sound_wide(const yv_sound *);
int yv_sound_convert(yv_sound *, const yv_frame *, float *, int);
int yv_attached(const yv_media *, int, yv_file *);
int yv_titles_new(yv_titles **, const yv_media *, int, char *, int);
void yv_titles_free(yv_titles *);
void yv_titles_script(const yv_titles *, yv_script *);
int yv_titles_read(yv_titles *, const yv_packet *, yv_shown *);
int yv_titles_part(const yv_titles *, int, yv_part *);
void yv_titles_flush(yv_titles *);
