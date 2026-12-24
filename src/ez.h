/* All the generated code needs. It includes no system headers, so it compiles in milliseconds. */
typedef unsigned long COLORREF;
#ifndef RGB
#define RGB(r, g, b) ((COLORREF)((r) | ((g) << 8) | ((b) << 16)))
#endif

typedef struct { const char *label, *shape; int x, y, z, w, h; COLORREF colour; void (*click)(void); } Button;
typedef struct { const char *title; const Button *buttons; int count; } Window;

/* defined by the generated code */
extern const Window windows[];
extern const int window_count, ez_dpi, ez_full;
extern const COLORREF start_background;

/* provided by runtime.c, which is compiled only once */
void ez_add(char *text, const char *more);
void ez_say(const char *text);
int ez_ask(const char *question, char *answer);
const char *ez_save(const char *path, const char *text); /* 0, or why it failed */
const char *ez_show_file(const char *path);
int ez_open_link(const char *url);
void ez_page(int page);
void ez_background(COLORREF colour);
int ez_random(int choices);
void ez_exit(void);