#define _POSIX_C_SOURCE 200809L
#include "fs.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

static char *copy_path(const char *path) {
    if (path == NULL) {
        return NULL;
    }

    size_t length = strlen(path);
    if (length == (size_t)-1) {
        return NULL;
    }
    char *copy = malloc(length + 1);
    if (copy != NULL) {
        memcpy(copy, path, length + 1);
    }
    return copy;
}

char *eg_fs_read_file(const char *path, size_t *out_size) {
    if (path == NULL) {
        return NULL;
    }

    FILE *stream = fopen(path, "rb");
    if (stream == NULL) {
        return NULL;
    }

    size_t size = 0;
    size_t capacity = 0;
    char *contents = NULL;
    char chunk[4096];

    for (;;) {
        size_t count = fread(chunk, 1, sizeof(chunk), stream);
        if (count != 0) {
            if (size > (size_t)-1 - count - 1) {
                free(contents);
                fclose(stream);
                return NULL;
            }
            size_t needed = size + count + 1;
            if (needed > capacity) {
                size_t new_capacity = capacity == 0 ? sizeof(chunk) : capacity;
                while (new_capacity < needed) {
                    if (new_capacity > ((size_t)-1 - 1) / 2) {
                        new_capacity = needed;
                        break;
                    }
                    new_capacity *= 2;
                }
                char *grown = realloc(contents, new_capacity);
                if (grown == NULL) {
                    free(contents);
                    fclose(stream);
                    return NULL;
                }
                contents = grown;
                capacity = new_capacity;
            }
            memcpy(contents + size, chunk, count);
            size += count;
        }

        if (count < sizeof(chunk)) {
            if (ferror(stream)) {
                free(contents);
                fclose(stream);
                return NULL;
            }
            if (feof(stream) || count == 0) {
                break;
            }
        }
    }

    if (contents == NULL) {
        contents = malloc(1);
    }
    if (contents == NULL) {
        fclose(stream);
        return NULL;
    }

    if (fclose(stream) != 0) {
        free(contents);
        return NULL;
    }
    contents[size] = '\0';
    if (out_size != NULL) {
        *out_size = size;
    }
    return contents;
}

enum eg_fs_write_file_result eg_fs_write_file(
    const char *path,
    const void *contents,
    size_t size
) {
    if (path == NULL || (contents == NULL && size != 0)) {
        return EG_FS_WRITE_FILE_ERROR;
    }

    FILE *stream = fopen(path, "wb");
    if (stream == NULL) {
        return EG_FS_WRITE_FILE_ERROR;
    }

    int failed = size != 0 && fwrite(contents, 1, size, stream) != size;
    if (fclose(stream) != 0) {
        failed = 1;
    }
    return failed ? EG_FS_WRITE_FILE_ERROR : EG_FS_WRITE_FILE_SUCCESS;
}

file_or_dir_type eg_fs_file_or_dir_type(const char *path) {
    struct stat status;
    if (path == NULL || stat(path, &status) != 0) {
        return EG_FS_FILE_OR_DIR_TYPE_UNKNOWN;
    }
    if (S_ISREG(status.st_mode)) {
        return EG_FS_FILE_OR_DIR_TYPE_FILE;
    }
    if (S_ISDIR(status.st_mode)) {
        return EG_FS_FILE_OR_DIR_TYPE_DIR;
    }
    return EG_FS_FILE_OR_DIR_TYPE_UNKNOWN;
}

int eg_fs_file_init(struct file *file, const char *path) {
    if (file == NULL || path == NULL) {
        return -1;
    }
    char *copy = copy_path(path);
    if (copy == NULL) {
        return -1;
    }
    file->path = copy;
    return 0;
}

void eg_fs_file_destroy(struct file *file) {
    if (file != NULL) {
        free(file->path);
        file->path = NULL;
    }
}

int eg_fs_directory_init(struct directory *directory, const char *path) {
    if (directory == NULL || path == NULL) {
        return -1;
    }
    char *copy = copy_path(path);
    if (copy == NULL) {
        return -1;
    }
    directory->path = copy;
    return 0;
}

void eg_fs_directory_destroy(struct directory *directory) {
    if (directory != NULL) {
        free(directory->path);
        directory->path = NULL;
    }
}

char *eg_fs_file_read(const struct file *file, size_t *out_size) {
    return file == NULL ? NULL : eg_fs_read_file(file->path, out_size);
}

enum eg_fs_write_file_result eg_fs_file_write(
    const struct file *file,
    const void *contents,
    size_t size
) {
    return file == NULL
        ? EG_FS_WRITE_FILE_ERROR
        : eg_fs_write_file(file->path, contents, size);
}

int eg_fs_directory_create(const struct directory *directory) {
    if (directory == NULL || directory->path == NULL) {
        return -1;
    }
    return mkdir(directory->path, 0777);
}

int eg_fs_directory_exists(const struct directory *directory) {
    return directory != NULL &&
        eg_fs_file_or_dir_type(directory->path) == EG_FS_FILE_OR_DIR_TYPE_DIR;
}

int eg_fs_file_or_dir_open(struct file_or_dir *entry, const char *path) {
    if (entry == NULL) {
        return -1;
    }

    file_or_dir_type type = eg_fs_file_or_dir_type(path);
    if (type == EG_FS_FILE_OR_DIR_TYPE_FILE) {
        if (eg_fs_file_init(&entry->value.file, path) != 0) {
            return -1;
        }
    } else if (type == EG_FS_FILE_OR_DIR_TYPE_DIR) {
        if (eg_fs_directory_init(&entry->value.directory, path) != 0) {
            return -1;
        }
    } else {
        return -1;
    }

    entry->type = type;
    return 0;
}

void eg_fs_file_or_dir_destroy(struct file_or_dir *entry) {
    if (entry == NULL) {
        return;
    }
    if (entry->type == EG_FS_FILE_OR_DIR_TYPE_FILE) {
        eg_fs_file_destroy(&entry->value.file);
    } else if (entry->type == EG_FS_FILE_OR_DIR_TYPE_DIR) {
        eg_fs_directory_destroy(&entry->value.directory);
    }
    entry->type = EG_FS_FILE_OR_DIR_TYPE_UNKNOWN;
}

int eg_fs_read_text(const char *path, const char **out_contents) {
    if (out_contents == NULL) {
        return -1;
    }
    *out_contents = NULL;

    size_t size = 0;
    char *contents = eg_fs_read_file(path, &size);
    if (contents == NULL) {
        return -1;
    }
    if (memchr(contents, '\0', size) != NULL) {
        free(contents);
        return -1;
    }

    *out_contents = contents;
    return 0;
}

int eg_fs_write_text(const char *path, const char *contents) {
    if (contents == NULL) {
        return -1;
    }
    return eg_fs_write_file(path, contents, strlen(contents)) == EG_FS_WRITE_FILE_SUCCESS
        ? 0
        : -1;
}

int eg_fs_create_directory(const char *path) {
    struct directory directory = {0};
    if (eg_fs_directory_init(&directory, path) != 0) {
        return -1;
    }
    int result = eg_fs_directory_create(&directory);
    eg_fs_directory_destroy(&directory);
    return result;
}

bool eg_fs_is_file(const char *path) {
    return eg_fs_file_or_dir_type(path) == EG_FS_FILE_OR_DIR_TYPE_FILE;
}

bool eg_fs_is_directory(const char *path) {
    return eg_fs_file_or_dir_type(path) == EG_FS_FILE_OR_DIR_TYPE_DIR;
}

void eg_fs_free_file_contents(const char *contents) {
    free((void *)contents);
}
