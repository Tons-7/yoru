#ifndef YORU_ASS_CONFIG_H
#define YORU_ASS_CONFIG_H

#define CONFIG_SOURCEVERSION "vendored"
#define CONFIG_LARGE_TILES 0
#define CONFIG_ASM 0

#define HAVE_STRDUP 1
#define HAVE_FSTAT 1

#if defined(_WIN32)
#define CONFIG_DIRECTWRITE 1
#elif defined(__APPLE__)
#define CONFIG_CORETEXT 1
#else
#define CONFIG_FONTCONFIG 1
#endif

#define HAVE_STRNDUP 1

#ifdef _MSC_VER
#include <string.h>
char *yt_strndup(const char *from, size_t most);
#define strndup yt_strndup
#endif

#define FT_New_Face yt_new_face
#define FT_New_Memory_Face yt_new_memory_face
#define FT_Open_Face yt_open_face
#define FT_Done_Face yt_done_face

#ifdef YORU_LIMIT_MEMORY
#include <stdlib.h>
#include <string.h>
void *yt_limited_malloc(size_t size);
void *yt_limited_calloc(size_t count, size_t size);
void yt_limited_free(void *block);
#define malloc(size) yt_limited_malloc(size)
#define calloc(count, size) yt_limited_calloc(count, size)
#define free(block) yt_limited_free(block)
#endif

#endif
