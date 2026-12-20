#include "internal.h"

/* Put the fz_context in thread-local storage */

#ifdef _WIN32
static CRITICAL_SECTION mutexes[FZ_LOCK_MAX];
#else
static pthread_mutex_t mutexes[FZ_LOCK_MAX];
#endif

static void lock(void *user, int lock)
{
    // suppress unused variable warning
    (void)user;
#ifdef _WIN32
    EnterCriticalSection(&mutexes[lock]);
#else
    (void)pthread_mutex_lock(&mutexes[lock]);
#endif
}

static void unlock(void *user, int lock)
{
    // suppress unused variable warning
    (void)user;
#ifdef _WIN32
    LeaveCriticalSection(&mutexes[lock]);
#else
    (void)pthread_mutex_unlock(&mutexes[lock]);
#endif
}

static const fz_locks_context locks =
    {
        NULL, /* user */
        lock,
        unlock};

/* Glimt: an upper limit for what MuPDF may allocate in all, so that a small
 * file that unpacks to gigabytes gives an error instead of filling the memory.
 * MuPDF empties its caches and tries again before it gives up. */
#ifdef _WIN32
#include <malloc.h>
#define block_size _msize
static volatile LONG64 allocated;
#define add_allocated(n) (InterlockedExchangeAdd64(&allocated, (LONG64)(n)) + (LONG64)(n))
#else
#ifdef __APPLE__
#include <malloc/malloc.h>
#define block_size malloc_size
#else
#include <malloc.h>
#define block_size malloc_usable_size
#endif
static long long allocated;
#define add_allocated(n) __atomic_add_fetch(&allocated, (long long)(n), __ATOMIC_RELAXED)
#endif
#define MAX_ALLOCATED (2048LL << 20)

static void *limited_malloc(void *user, size_t size)
{
    void *p;
    (void)user;
    if (size > (size_t)MAX_ALLOCATED || add_allocated(0) + (long long)size > MAX_ALLOCATED)
        return NULL;
    p = malloc(size);
    if (p)
        (void)add_allocated(block_size(p));
    return p;
}

static void limited_free(void *user, void *p)
{
    (void)user;
    if (p)
        (void)add_allocated(-(long long)block_size(p));
    free(p);
}

static void *limited_realloc(void *user, void *old, size_t size)
{
    long long before = old ? (long long)block_size(old) : 0;
    void *p;
    (void)user;
    if (size > (size_t)MAX_ALLOCATED ||
        ((long long)size > before && add_allocated(0) + (long long)size - before > MAX_ALLOCATED))
        return NULL;
    p = realloc(old, size);
    if (p)
        (void)add_allocated((long long)block_size(p) - before);
    return p;
}

static const fz_alloc_context limited_alloc =
    {
        NULL, /* user */
        limited_malloc,
        limited_realloc,
        limited_free};

/* Context */
void mupdf_drop_base_context(fz_context *ctx)
{
    int i;
    for (i = 0; i < FZ_LOCK_MAX; i++)
    {
#ifdef _WIN32
        DeleteCriticalSection(&mutexes[i]);
#else
        (void)pthread_mutex_destroy(&mutexes[i]);
#endif
    }

    fz_drop_context(ctx);
    ctx = NULL;
}

fz_context *mupdf_new_base_context()
{
    int i;
    for (i = 0; i < FZ_LOCK_MAX; i++)
    {
#ifdef _WIN32
        InitializeCriticalSection(&mutexes[i]);
#else
        (void)pthread_mutex_init(&mutexes[i], NULL);
#endif
    }
    fz_context *ctx = fz_new_context(&limited_alloc, &locks, FZ_STORE_DEFAULT);
    if (!ctx)
    {
        mupdf_drop_base_context(ctx);
        return NULL;
    }
    fz_try(ctx) {
        fz_register_document_handlers(ctx);
    }
    fz_catch(ctx) {
        mupdf_drop_base_context(ctx);
    }
    // Disable default warning & error printing
    fz_set_warning_callback(ctx, NULL, NULL);
    fz_set_error_callback(ctx, NULL, NULL);
    return ctx;
}
