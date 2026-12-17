// One guest main database and its rollback journal. The mount is volatile:
// writes, truncation and unlink publish to the same guest store immediately.
// xSync does not provide host storage or power-loss durability.
// SQLite 3.44.3 sqlite3.h: sqlite3_io_methods, xRead and sqlite3_vfs.
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#include "sqlite3.h"

typedef struct {
    sqlite3_file file;
    int fd;
    int lock;
} GuestFile;

static GuestFile *active;
static GuestFile *journal;
// sqlite3.h:1338–1344 guarantees this name is valid until main xClose.
static const char *main_path;

static int is_journal(const char *path) {
    if (!main_path || !path) return 0;
    size_t n = strlen(main_path);
    return strncmp(path, main_path, n) == 0 && strcmp(path + n, "-journal") == 0;
}

static int release(sqlite3_file *file) {
    GuestFile *f = (GuestFile *)file;
    if (f == journal) journal = NULL;
    else if (f == active) {
        active = NULL;
        main_path = NULL;
    } else return SQLITE_IOERR_CLOSE;
    int result = close(f->fd);
    file->pMethods = NULL;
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

// sqlite3.h:694–715, sqlite3.c:60067–60104,60840–60855. The pager
// chooses the sync points. The DATAONLY bit selects the descriptor API.
static int sync_file(sqlite3_file *file, int flags) {
    GuestFile *f = (GuestFile *)file;
    int mode = flags & ~SQLITE_SYNC_DATAONLY;
    if ((f != active && f != journal) ||
        (mode != SQLITE_SYNC_NORMAL && mode != SQLITE_SYNC_FULL))
        return SQLITE_IOERR_FSYNC;
    int result = flags & SQLITE_SYNC_DATAONLY ? fdatasync(f->fd) : fsync(f->fd);
    return result == 0 ? SQLITE_OK : SQLITE_IOERR_FSYNC;
}

// sqlite3.c:137866–137899. Let SQLite handle supported PRAGMAs itself.
// Reject unsupported requests before SQLite can silently retain another mode.
static int control(sqlite3_file *file, int op, void *arg) {
    if (op != SQLITE_FCNTL_PRAGMA) return SQLITE_NOTFOUND;
    char **args = arg;
    const char *name = args[1], *mode = args[2];
    if (!mode) return SQLITE_NOTFOUND;
    if (!sqlite3_stricmp(name, "journal_mode")) {
        // sqlite3.c:58576–58592. TRUNCATE uses xTruncate and syncs
        // the zero length in FULL mode. DELETE unlinks the journal.
        if (!sqlite3_stricmp(mode, "delete") || !sqlite3_stricmp(mode, "memory") ||
            !sqlite3_stricmp(mode, "truncate"))
            return SQLITE_NOTFOUND;
    } else if (!sqlite3_stricmp(name, "synchronous")) {
        if (!sqlite3_stricmp(mode, "off") || !sqlite3_stricmp(mode, "normal") ||
            !sqlite3_stricmp(mode, "full") ||
            (mode[0] >= '0' && mode[0] <= '2' && !mode[1])) return SQLITE_NOTFOUND;
    } else if (!sqlite3_stricmp(name, "locking_mode")) {
        if (!sqlite3_stricmp(mode, "normal")) return SQLITE_NOTFOUND;
    } else return SQLITE_NOTFOUND;
    args[0] = sqlite3_mprintf("unsupported guest %s mode: %s", name, mode);
    return args[0] ? SQLITE_ERROR : SQLITE_NOMEM;
}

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
    // sqlite3.c:61674,61814,62332–62346. Recovery opens the same
    // journal read-only for inspection, then read/write without O_CREAT.
    const int main = !!(flags & SQLITE_OPEN_MAIN_DB);
    const int log = !!(flags & SQLITE_OPEN_MAIN_JOURNAL);
    const int allowed = SQLITE_OPEN_MAIN_DB | SQLITE_OPEN_MAIN_JOURNAL |
                        SQLITE_OPEN_READONLY | SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE;
    if (!path || path[0] != '/' || main == log || (flags & ~allowed) ||
        !!(flags & SQLITE_OPEN_READONLY) == !!(flags & SQLITE_OPEN_READWRITE) ||
        ((flags & SQLITE_OPEN_READONLY) && (flags & SQLITE_OPEN_CREATE)))
        return SQLITE_CANTOPEN;
    if (main && (active || journal)) return SQLITE_BUSY;
    if (log && !is_journal(path)) return SQLITE_CANTOPEN;
    if (log && journal) return SQLITE_BUSY;
    int mode = (flags & SQLITE_OPEN_READONLY) ? O_RDONLY : O_RDWR;
    if (flags & SQLITE_OPEN_CREATE) mode |= O_CREAT;
    f->fd = open(path, mode, 0600);
    if (f->fd < 0) return SQLITE_CANTOPEN;
    if (out) *out = flags;
    f->lock = SQLITE_LOCK_NONE;
    file->pMethods = &methods;
    if (main) {
        active = f;
        main_path = path;
    } else journal = f;
    return SQLITE_OK;
}


static int guest_path(sqlite3_vfs *vfs, const char *path, int n, char *out) {
    if (path[0] != '/' || strlen(path) >= (size_t)n) return SQLITE_CANTOPEN;
    memcpy(out, path, strlen(path) + 1);
    return SQLITE_OK;
}

static int guest_access(sqlite3_vfs *vfs, const char *path, int kind, int *out) {
    // sqlite3.c:44354–44376. Empty regular files are not hot journals.
    if (kind == SQLITE_ACCESS_EXISTS) {
        struct stat st;
        *out = stat(path, &st) == 0 && (!S_ISREG(st.st_mode) || st.st_size > 0);
        return SQLITE_OK;
    }
    int mode = kind == SQLITE_ACCESS_READ ? R_OK : R_OK | W_OK;
    *out = access(path, mode) == 0;
    if (*out || errno == ENOENT || errno == EACCES) return SQLITE_OK;
    return SQLITE_IOERR_ACCESS;
}

// sqlite3.c:44306–44343,58604–58611. EXTRA requires directory sync.
static int guest_delete(sqlite3_vfs *vfs, const char *path, int sync) {
    if (sync) return SQLITE_IOERR_DIR_FSYNC;
    if (journal || !is_journal(path)) return SQLITE_IOERR_DELETE;
    if (unlink(path) == 0) return SQLITE_OK;
    return errno == ENOENT ? SQLITE_IOERR_DELETE_NOENT : SQLITE_IOERR_DELETE;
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
