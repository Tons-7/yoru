#include <dlfcn.h>
#include <pthread.h>
#include <stddef.h>
#include <va/va.h>
#include <va/va_drm.h>

static void *common;
static void *cards;

static void open_both(void) {
    common = dlopen("libva.so.2", RTLD_NOW | RTLD_LOCAL);
    if (common) cards = dlopen("libva-drm.so.2", RTLD_NOW | RTLD_LOCAL);
}

static void *find(const char *name) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, open_both);
    if (!common || !cards) return NULL;
    void *found = dlsym(common, name);
    return found ? found : dlsym(cards, name);
}

#define PASS(back, name, takes, gives, missing)                   \
    back name takes {                                             \
        __typeof__(name) *real = (__typeof__(name) *)find(#name); \
        return real ? real gives : (missing);                     \
    }

#define PASS_STATUS(name, takes, gives) PASS(VAStatus, name, takes, gives, VA_STATUS_ERROR_UNIMPLEMENTED)

PASS(VADisplay, vaGetDisplayDRM, (int fd), (fd), NULL)
PASS(const char *, vaErrorStr, (VAStatus code), (code), "libva is missing")
PASS(const char *, vaQueryVendorString, (VADisplay on), (on), NULL)
PASS(int, vaMaxNumProfiles, (VADisplay on), (on), 0)
PASS(int, vaMaxNumImageFormats, (VADisplay on), (on), 0)
PASS(VAMessageCallback, vaSetErrorCallback, (VADisplay on, VAMessageCallback call, void *with), (on, call, with), NULL)
PASS(VAMessageCallback, vaSetInfoCallback, (VADisplay on, VAMessageCallback call, void *with), (on, call, with), NULL)
PASS_STATUS(vaSetDriverName, (VADisplay on, char *name), (on, name))
PASS_STATUS(vaInitialize, (VADisplay on, int *major, int *minor), (on, major, minor))
PASS_STATUS(vaTerminate, (VADisplay on), (on))
PASS_STATUS(vaQueryConfigProfiles, (VADisplay on, VAProfile *list, int *count), (on, list, count))
PASS_STATUS(vaCreateConfig,
            (VADisplay on, VAProfile profile, VAEntrypoint entry, VAConfigAttrib *list, int count, VAConfigID *made),
            (on, profile, entry, list, count, made))
PASS_STATUS(vaDestroyConfig, (VADisplay on, VAConfigID config), (on, config))
PASS_STATUS(vaQuerySurfaceAttributes, (VADisplay on, VAConfigID config, VASurfaceAttrib *list, unsigned int *count),
            (on, config, list, count))
PASS_STATUS(vaCreateSurfaces,
            (VADisplay on, unsigned int format, unsigned int width, unsigned int height, VASurfaceID *surfaces,
             unsigned int count, VASurfaceAttrib *list, unsigned int listed),
            (on, format, width, height, surfaces, count, list, listed))
PASS_STATUS(vaDestroySurfaces, (VADisplay on, VASurfaceID *surfaces, int count), (on, surfaces, count))
PASS_STATUS(vaCreateContext,
            (VADisplay on, VAConfigID config, int width, int height, int flag, VASurfaceID *surfaces, int count,
             VAContextID *made),
            (on, config, width, height, flag, surfaces, count, made))
PASS_STATUS(vaDestroyContext, (VADisplay on, VAContextID context), (on, context))
PASS_STATUS(vaCreateBuffer,
            (VADisplay on, VAContextID context, VABufferType type, unsigned int size, unsigned int count, void *data,
             VABufferID *made),
            (on, context, type, size, count, data, made))
PASS_STATUS(vaMapBuffer, (VADisplay on, VABufferID buffer, void **data), (on, buffer, data))
PASS_STATUS(vaUnmapBuffer, (VADisplay on, VABufferID buffer), (on, buffer))
PASS_STATUS(vaDestroyBuffer, (VADisplay on, VABufferID buffer), (on, buffer))
PASS_STATUS(vaAcquireBufferHandle, (VADisplay on, VABufferID buffer, VABufferInfo *about), (on, buffer, about))
PASS_STATUS(vaReleaseBufferHandle, (VADisplay on, VABufferID buffer), (on, buffer))
PASS_STATUS(vaExportSurfaceHandle, (VADisplay on, VASurfaceID surface, uint32_t type, uint32_t flags, void *about),
            (on, surface, type, flags, about))
PASS_STATUS(vaBeginPicture, (VADisplay on, VAContextID context, VASurfaceID surface), (on, context, surface))
PASS_STATUS(vaRenderPicture, (VADisplay on, VAContextID context, VABufferID *buffers, int count),
            (on, context, buffers, count))
PASS_STATUS(vaEndPicture, (VADisplay on, VAContextID context), (on, context))
PASS_STATUS(vaSyncSurface, (VADisplay on, VASurfaceID surface), (on, surface))
PASS_STATUS(vaQueryImageFormats, (VADisplay on, VAImageFormat *list, int *count), (on, list, count))
PASS_STATUS(vaCreateImage, (VADisplay on, VAImageFormat *format, int width, int height, VAImage *made),
            (on, format, width, height, made))
PASS_STATUS(vaDeriveImage, (VADisplay on, VASurfaceID surface, VAImage *made), (on, surface, made))
PASS_STATUS(vaDestroyImage, (VADisplay on, VAImageID image), (on, image))
PASS_STATUS(vaGetImage,
            (VADisplay on, VASurfaceID surface, int x, int y, unsigned int width, unsigned int height, VAImageID image),
            (on, surface, x, y, width, height, image))
PASS_STATUS(vaPutImage,
            (VADisplay on, VASurfaceID surface, VAImageID image, int from_x, int from_y, unsigned int from_width,
             unsigned int from_height, int x, int y, unsigned int width, unsigned int height),
            (on, surface, image, from_x, from_y, from_width, from_height, x, y, width, height))

#if VA_CHECK_VERSION(1, 21, 0)
VAStatus vaMapBuffer2(VADisplay on, VABufferID buffer, void **data, uint32_t flags) {
    __typeof__(vaMapBuffer2) *real = (__typeof__(vaMapBuffer2) *)find("vaMapBuffer2");
    return real ? real(on, buffer, data, flags) : vaMapBuffer(on, buffer, data);
}
#endif
