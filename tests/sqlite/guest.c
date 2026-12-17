// Single-connection VFS shared by the probe and guest library. The writable
// mount is volatile. Only main files are allowed, with an in-memory journal
// and explicit synchronous=OFF. No host file or locking APIs are involved.
// SQLite 3.44.3 sqlite3.h: sqlite3_io_methods, xRead and sqlite3_vfs.
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "sqlite3.h"

typedef struct {
    sqlite3_file file;
    int fd;
    int lock;
} GuestFile;

static GuestFile *active;

static int release(sqlite3_file *file) {
    int result = close(((GuestFile *)file)->fd);
    active = NULL;
    return result == 0 ? SQLITE_OK : SQLITE_IOERR_CLOSE;
}

static int load(sqlite3_file *file, void *buffer, int n, sqlite3_int64 pos) {
    ssize_t count = pread(((GuestFile *)file)->fd, buffer, n, pos);
    if (count < 0) return SQLITE_IOERR_READ;
    if (count == n) return SQLITE_OK;
    memset((char *)buffer + count, 0, n - count);
    return SQLITE_IOERR_SHORT_READ;
}

static int store(sqlite3_file *file, const void *buffer, int n, sqlite3_int64 pos) {
    ssize_t count = pwrite(((GuestFile *)file)->fd, buffer, n, pos);
    if (count == n) return SQLITE_OK;
    if (count >= 0 || errno == ENOSPC || errno == EFBIG) return SQLITE_FULL;
    return SQLITE_IOERR_WRITE;
}

static int resize(sqlite3_file *file, sqlite3_int64 n) {
    return ftruncate(((GuestFile *)file)->fd, n) == 0 ? SQLITE_OK : SQLITE_IOERR_TRUNCATE;
}

static int length(sqlite3_file *file, sqlite3_int64 *n) {
    *n = lseek(((GuestFile *)file)->fd, 0, SEEK_END);
    return *n < 0 ? SQLITE_IOERR_FSTAT : SQLITE_OK;
}

static int sync_file(sqlite3_file *file, int flags) { return SQLITE_IOERR_FSYNC; }
static int control(sqlite3_file *file, int op, void *arg) { return SQLITE_NOTFOUND; }
static int sector(sqlite3_file *file) { return 4096; }
static int capabilities(sqlite3_file *file) { return 0; }

static int lock_file(sqlite3_file *file, int level) {
    GuestFile *f = (GuestFile *)file;
    if (active != f) return SQLITE_IOERR_LOCK;
    if (level > f->lock) f->lock = level;
    return SQLITE_OK;
}

static int unlock_file(sqlite3_file *file, int level) {
    GuestFile *f = (GuestFile *)file;
    if (active != f) return SQLITE_IOERR_UNLOCK;
    if (level < f->lock) f->lock = level;
    return SQLITE_OK;
}

static int reserved(sqlite3_file *file, int *out) {
    *out = ((GuestFile *)file)->lock >= SQLITE_LOCK_RESERVED;
    return SQLITE_OK;
}

static const sqlite3_io_methods methods = {
    1, release, load, store, resize, sync_file, length, lock_file, unlock_file,
    reserved, control, sector, capabilities
};

static int guest_open(sqlite3_vfs *vfs, const char *path, sqlite3_file *file, int flags, int *out) {
    GuestFile *f = (GuestFile *)file;
    file->pMethods = NULL;
    if (!path || path[0] != '/' || !(flags & SQLITE_OPEN_MAIN_DB)
        || flags & (SQLITE_OPEN_DELETEONCLOSE | SQLITE_OPEN_EXCLUSIVE)) return SQLITE_CANTOPEN;
    if (active) return SQLITE_BUSY;
    int mode = (flags & SQLITE_OPEN_READONLY) ? O_RDONLY : O_RDWR;
    if (flags & SQLITE_OPEN_CREATE) mode |= O_CREAT;
    f->fd = open(path, mode, 0600);
    if (f->fd < 0) return SQLITE_CANTOPEN;
    if (out) *out = flags;
    f->lock = SQLITE_LOCK_NONE;
    file->pMethods = &methods;
    active = f;
    return SQLITE_OK;
}


static int guest_path(sqlite3_vfs *vfs, const char *path, int n, char *out) {
    if (path[0] != '/' || strlen(path) >= (size_t)n) return SQLITE_CANTOPEN;
    memcpy(out, path, strlen(path) + 1);
    return SQLITE_OK;
}

static int guest_access(sqlite3_vfs *vfs, const char *path, int kind, int *out) {
    int mode = kind == SQLITE_ACCESS_EXISTS ? F_OK :
               kind == SQLITE_ACCESS_READ ? R_OK : R_OK | W_OK;
    *out = access(path, mode) == 0;
    if (*out || errno == ENOENT || errno == EACCES) return SQLITE_OK;
    return SQLITE_IOERR_ACCESS;
}

static int guest_delete(sqlite3_vfs *vfs, const char *path, int sync) {
    return SQLITE_IOERR_DELETE;
}

static int random_bytes(sqlite3_vfs *vfs, int n, char *out) {
    int fd = open("/dev/urandom", O_RDONLY);
    if (fd < 0) return 0;
    ssize_t count = read(fd, out, n);
    close(fd);
    return count < 0 ? 0 : (int)count;
}

static int current_time(sqlite3_vfs *vfs, sqlite3_int64 *millis) {
    struct timespec ts;
    if (clock_gettime(CLOCK_REALTIME, &ts)) return SQLITE_IOERR;
    // The SQLite VFS reports milliseconds since the Julian epoch.
    *millis = 210866760000000LL + 1000 * ts.tv_sec + ts.tv_nsec / 1000000;
    return SQLITE_OK;
}


static sqlite3_vfs memory = {
    .iVersion = 2, .szOsFile = sizeof(GuestFile), .mxPathname = 4096,
    .zName = "guest", .xOpen = guest_open, .xFullPathname = guest_path,
    .xAccess = guest_access, .xDelete = guest_delete, .xRandomness = random_bytes,
    .xCurrentTimeInt64 = current_time,
};


int sqlite3_os_init(void) {
    return sqlite3_vfs_register(&memory, 1);
}
int sqlite3_os_end(void) { return sqlite3_vfs_unregister(&memory); }
