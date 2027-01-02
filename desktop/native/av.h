#ifndef YORU_AV_H
#define YORU_AV_H

#include <stdint.h>

#define YV_OK 0
#define YV_WAIT 1
#define YV_END 2
#define YV_FAIL -1

typedef struct yv_media yv_media;
typedef struct yv_decoder yv_decoder;
typedef struct yv_sound yv_sound;
typedef struct yv_titles yv_titles;
typedef struct AVPacket yv_packet;
typedef struct AVFrame yv_frame;

typedef struct yv_stream {
    int32_t kind;
    int32_t width;
    int32_t height;
    int32_t channels;
    int32_t chosen;
    int32_t forced;
    double rate;
    char codec[32];
    char language[16];
    char title[128];
} yv_stream;

typedef struct yv_facts {
    double seconds;
    double shape;
    char transfer[32];
} yv_facts;

typedef struct yv_chapter {
    double start;
    double end;
    char title[256];
} yv_chapter;

typedef struct yv_picture {
    double at;
    double lasts;
    void *texture;
    int32_t slice;
    int32_t width;
    int32_t height;
    int32_t left;
    int32_t top;
    int32_t shown_width;
    int32_t shown_height;
    double shape;
    int32_t depth;
    int32_t chroma_x;
    int32_t chroma_y;
    int32_t matrix;
    int32_t primaries;
    int32_t transfer;
    int32_t full_range;
    int32_t siting;
    const uint8_t *planes[3];
    int32_t strides[3];
    int32_t dolby_only;
    int32_t interlaced;
    int32_t brightest;
    int32_t average;
    double master_peak;
    double master_black;
} yv_picture;

typedef struct yv_file {
    const char *name;
    const char *type;
    const uint8_t *bytes;
    int32_t size;
} yv_file;

typedef struct yv_script {
    const uint8_t *header;
    int32_t size;
    int32_t own_order;
    int32_t pictures;
} yv_script;

typedef struct yv_shown {
    double at;
    double lasts;
    int32_t width;
    int32_t height;
    int32_t parts;
} yv_shown;

typedef struct yv_part {
    const char *text;
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
} yv_part;

int yv_versions(int32_t *codec, int32_t *format, int32_t *util);

int yv_open(yv_media **out, const char *url, const char *headers, volatile int32_t *stop, char *why, int room);
void yv_close(yv_media *media);
double yv_length(const yv_media *media);
int yv_streams(const yv_media *media);
int yv_describe(const yv_media *media, int index, yv_stream *out);
int yv_facts_of(const yv_media *media, int index, yv_facts *out);
int yv_chapters(const yv_media *media);
int yv_chapter_at(const yv_media *media, int index, yv_chapter *out);
void yv_use(yv_media *media, int index, int wanted);
int yv_read(yv_media *media, yv_packet **out, int *stream, char *why, int room);
int yv_seek(yv_media *media, double seconds, char *why, int room);

double yv_packet_at(const yv_media *media, const yv_packet *packet);
double yv_packet_lasts(const yv_media *media, const yv_packet *packet);
int yv_packet_size(const yv_packet *packet);
int yv_packet_key(const yv_packet *packet);
void yv_packet_free(yv_packet *packet);

int yv_decoder_new(yv_decoder **out, yv_media *media, int stream, void *device, char *why, int room);
void yv_decoder_free(yv_decoder *decoder);
int yv_send(yv_decoder *decoder, const yv_packet *packet);
int yv_receive(yv_decoder *decoder, yv_frame **out);
void yv_flush(yv_decoder *decoder);
void yv_hurry(yv_decoder *decoder, int hurries);

int yv_look(yv_decoder *decoder, yv_frame **frame, yv_picture *out);
double yv_frame_at(const yv_decoder *decoder, const yv_frame *frame);
void yv_frame_free(yv_frame *frame);
int yv_frame_channels(const yv_frame *frame);

yv_sound *yv_sound_new(int rate);
void yv_sound_free(yv_sound *sound);
void yv_sound_clear(yv_sound *sound);
int yv_sound_room(yv_sound *sound, const yv_frame *frame);
int yv_sound_wide(const yv_sound *sound);
int yv_sound_convert(yv_sound *sound, const yv_frame *frame, float *out, int room);

int yv_attached(const yv_media *media, int index, yv_file *out);

int yv_titles_new(yv_titles **out, const yv_media *media, int index, char *why, int room);
void yv_titles_free(yv_titles *titles);
void yv_titles_script(const yv_titles *titles, yv_script *out);
int yv_titles_read(yv_titles *titles, const yv_packet *packet, yv_shown *out);
int yv_titles_part(const yv_titles *titles, int index, yv_part *out);
int yv_titles_paint(const yv_titles *titles, int index, uint8_t *out, int room);
void yv_titles_flush(yv_titles *titles);

#endif
