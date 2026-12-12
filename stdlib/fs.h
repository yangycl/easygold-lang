/* EasyGold standard library: fs
 * Linked when the program contains: usstd fs;
 */
#ifndef EASYGOLD_STDLIB_FS_H
#define EASYGOLD_STDLIB_FS_H

#include <stddef.h>

enum eg_fs_write_file_result {
    EG_FS_WRITE_FILE_SUCCESS = 0,
    EG_FS_WRITE_FILE_ERROR = 1,
};

typedef enum file_or_dir_type {
    EG_FS_FILE_OR_DIR_TYPE_FILE = 0,
    EG_FS_FILE_OR_DIR_TYPE_DIR = 1,
    EG_FS_FILE_OR_DIR_TYPE_UNKNOWN = 2,
} file_or_dir_type;

struct file {
    char *path;
};

struct directory {
    char *path;
};

struct file_or_dir {
    file_or_dir_type type;
    union {
        struct file file;
        struct directory directory;
    } value;
};

/* Read an entire file into a NUL-terminated allocation owned by the caller. */
char *eg_fs_read_file(const char *path, size_t *out_size);

/* Write exactly size bytes, replacing any existing file contents. */
enum eg_fs_write_file_result eg_fs_write_file(
    const char *path,
    const void *contents,
    size_t size
);

/* Return UNKNOWN for paths that do not refer to a regular file or directory. */
file_or_dir_type eg_fs_file_or_dir_type(const char *path);

/* Initialize objects with a copied path; destroy objects when no longer needed. */
int eg_fs_file_init(struct file *file, const char *path);
void eg_fs_file_destroy(struct file *file);
int eg_fs_directory_init(struct directory *directory, const char *path);
void eg_fs_directory_destroy(struct directory *directory);

char *eg_fs_file_read(const struct file *file, size_t *out_size);
enum eg_fs_write_file_result eg_fs_file_write(
    const struct file *file,
    const void *contents,
    size_t size
);

/* Create a single directory (its parent must already exist). */
int eg_fs_directory_create(const struct directory *directory);
int eg_fs_directory_exists(const struct directory *directory);

/* Inspect a path and initialize the matching tagged object. */
int eg_fs_file_or_dir_open(struct file_or_dir *entry, const char *path);
void eg_fs_file_or_dir_destroy(struct file_or_dir *entry);

#endif /* EASYGOLD_STDLIB_FS_H */
