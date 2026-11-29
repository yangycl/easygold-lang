#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
#include <string.h>

typedef struct eg_string_node { char *value; struct eg_string_node *next; } eg_string_node;
static eg_string_node *eg_allocated_strings = NULL;
static bool eg_string_cleanup_registered = false;
static void eg_internal_free_strings(void) {
    eg_string_node *node = eg_allocated_strings;
    while (node != NULL) { eg_string_node *next = node->next; free(node->value); free(node); node = next; }
}
static const char *eg_internal_string_concat(const char *left, const char *right) {
    if (!eg_string_cleanup_registered) {
        if (atexit(eg_internal_free_strings) != 0) { fputs("cannot register string cleanup\n", stderr); exit(1); }
        eg_string_cleanup_registered = true;
    }
    size_t left_len = strlen(left), right_len = strlen(right);
    if (right_len == SIZE_MAX || left_len > SIZE_MAX - right_len - 1) { fputs("string too large\n", stderr); exit(1); }
    char *result = malloc(left_len + right_len + 1);
    if (result == NULL) { fputs("out of memory\n", stderr); exit(1); }
    memcpy(result, left, left_len); memcpy(result + left_len, right, right_len + 1);
    eg_string_node *node = malloc(sizeof *node);
    if (node == NULL) { free(result); fputs("out of memory\n", stderr); exit(1); }
    node->value = result; node->next = eg_allocated_strings; eg_allocated_strings = node;
    return result;
}
void eg_fn_ask_name(void);
int32_t eg_fn_sum_to(const int32_t eg_var_n);
int32_t main(void);

void eg_fn_ask_name(void) {
    const char * eg_var_name = "";
    printf("%s\n", "\127\150\141\164\040\151\163\040\171\157\165\162\040\156\141\155\145\077");
    { char _buffer[1024]; if (scanf("%1023s", _buffer) != 1) { fputs("input error\n", stderr); exit(1); } size_t _len = strlen(_buffer) + 1; char *_value = malloc(_len); if (_value == NULL) { fputs("out of memory\n", stderr); exit(1); } memcpy(_value, _buffer, _len); eg_var_name = _value; }
    const char *const eg_var_greeting = eg_internal_string_concat("\110\145\154\154\157\054\040", eg_var_name);
    printf("%s\n", eg_var_greeting);
}
int32_t eg_fn_sum_to(const int32_t eg_var_n) {
    int32_t eg_var_total = 0;
    int32_t eg_var_i = 1;
    while ((eg_var_i <= eg_var_n)) {
        eg_var_total = (eg_var_total + eg_var_i);
        eg_var_i = (eg_var_i + 1);
    }
    return eg_var_total;
}
int32_t main(void) {
    const char *const eg_var_greeting = eg_internal_string_concat("\110\145\154\154\157\054\040", "\105\141\163\171\107\157\154\144");
    printf("%s\n", eg_var_greeting);
    const int32_t eg_var_result = eg_fn_sum_to(5);
    printf("%" PRId32 "\n", eg_var_result);
    if ((eg_var_result == 15)) {
        printf("%s\n", (true) ? "true" : "false");
    } else {
        printf("%s\n", (false) ? "true" : "false");
    }
    eg_fn_ask_name();
    return 0;
}
