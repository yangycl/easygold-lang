/* EasyGold standard library: io */
#define _POSIX_C_SOURCE 200809L
#include "io.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <sys/types.h>

void eg_println(const char *s) {
	if (s == NULL) {
		fputc('\n', stdout);
		return;
	}
	fputs(s, stdout);
	fputc('\n', stdout);
	fflush(stdout);
}

void eg_print_str(const char *s) {
	if (s != NULL) {
		fputs(s, stdout);
		fflush(stdout);
	}
}

static int read_line_alloc(char **out) {
	char *line = NULL;
	size_t cap = 0;
	ssize_t n = getline(&line, &cap, stdin);
	if (n < 0) {
		free(line);
		*out = NULL;
		return -1;
	}
	while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r')) {
		line[--n] = '\0';
	}
	*out = line;
	return 0;
}

int eg_read_line(const char **out) {
	char *line = NULL;
	if (read_line_alloc(&line) != 0) {
		*out = NULL;
		return -1;
	}
	*out = line;
	return 0;
}

int eg_read_i32(int32_t *out) {
	char *line = NULL;
	if (read_line_alloc(&line) != 0) {
		return -1;
	}
	char *end = NULL;
	errno = 0;
	long v = strtol(line, &end, 10);
	free(line);
	if (errno != 0 || end == line) {
		return -1;
	}
	*out = (int32_t)v;
	return 0;
}

int eg_read_i64(int64_t *out) {
	char *line = NULL;
	if (read_line_alloc(&line) != 0) {
		return -1;
	}
	char *end = NULL;
	errno = 0;
	long long v = strtoll(line, &end, 10);
	free(line);
	if (errno != 0 || end == line) {
		return -1;
	}
	*out = (int64_t)v;
	return 0;
}

int eg_read_f64(double *out) {
	char *line = NULL;
	if (read_line_alloc(&line) != 0) {
		return -1;
	}
	char *end = NULL;
	errno = 0;
	double v = strtod(line, &end);
	free(line);
	if (errno != 0 || end == line) {
		return -1;
	}
	*out = v;
	return 0;
}
