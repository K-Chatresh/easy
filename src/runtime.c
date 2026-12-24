#include <windows.h>
#include <shellapi.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>

#include "ez.h"

static HWND app, box, field;
static int current = 0, dpi = 96;
static HFONT font;

/* Converts design pixels to screen pixels. Stays 1:1 when not DPI aware. */
static int S(int v) { return MulDiv(v, dpi, 96); }
static BOOL CALLBACK set_font(HWND h, LPARAM f) { SendMessageA(h, WM_SETFONT, f, TRUE); return TRUE; }

void ez_add(char *m, const char *s) { strncat(m, s, 4095 - strlen(m)); }
void ez_say(const char *m) { MessageBoxA(app, m, "Easy", MB_OK); }

const char *ez_save(const char *path, const char *text) {
  FILE *f = fopen(path, "a");
  if (!f) return strerror(errno);
  fprintf(f, "%s\n", text);
  return fclose(f) ? strerror(errno) : 0;
}

const char *ez_show_file(const char *path) {
  char m[4096];
  FILE *f = fopen(path, "r");
  if (!f) return strerror(errno);
  m[fread(m, 1, 4095, f)] = 0;
  fclose(f);
  ez_say(m);
  return 0;
}

int ez_open_link(const char *url) { return (INT_PTR)ShellExecuteA(0, "open", url, 0, 0, SW_SHOWNORMAL) > 32; }
void ez_page(int page) { PostMessageA(app, WM_APP + 1, page, 0); }
void ez_background(COLORREF colour) { SendMessageA(app, WM_APP + 2, colour, 0); }
void ez_exit(void) { exit(0); }

int ez_random(int choices) {
  static int seeded;
  if (!seeded) { srand(GetTickCount()); seeded = 1; }
  return rand() % choices;
}

static LRESULT CALLBACK ask_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
  if (msg == WM_COMMAND && (LOWORD(wp) == IDOK || LOWORD(wp) == IDCANCEL)) { SetWindowLongPtrA(h, GWLP_USERDATA, LOWORD(wp) == IDOK ? 1 : 2); return 0; }
  if (msg == WM_CLOSE) { SetWindowLongPtrA(h, GWLP_USERDATA, 2); return 0; }
  return DefWindowProcA(h, msg, wp, lp);
}

/* Small input box. Returns 0 if the user cancels. */
int ez_ask(const char *question, char *out) {
  MSG msg;
  LONG_PTR answer = 0; /* 1 = OK, 2 = cancelled */
  box = CreateWindowA("ez_ask", "Easy", WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE, S(200), S(200), S(320), S(160), app, 0, 0, 0);
  CreateWindowA("STATIC", question, WS_CHILD | WS_VISIBLE, S(16), S(12), S(270), S(20), box, 0, 0, 0);
  field = CreateWindowA("EDIT", "", WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL, S(16), S(38), S(270), S(24), box, 0, 0, 0);
  CreateWindowA("BUTTON", "OK", WS_CHILD | WS_VISIBLE | BS_DEFPUSHBUTTON, S(206), S(76), S(80), S(28), box, (HMENU)IDOK, 0, 0);
  EnumChildWindows(box, set_font, (LPARAM)font);
  EnableWindow(app, FALSE);
  SetFocus(field);
  while (!(answer = GetWindowLongPtrA(box, GWLP_USERDATA)) && GetMessageA(&msg, 0, 0, 0) > 0) {
    if (msg.message == WM_KEYDOWN && (msg.wParam == VK_RETURN || msg.wParam == VK_ESCAPE)) {
      SetWindowLongPtrA(box, GWLP_USERDATA, msg.wParam == VK_RETURN ? 1 : 2);
      continue;
    }
    TranslateMessage(&msg);
    DispatchMessageA(&msg);
  }
  if (answer == 1) GetWindowTextA(field, out, 1024);
  EnableWindow(app, TRUE);
  DestroyWindow(box);
  return answer == 1;
}

static HRGN shape_of(const Button *b) {
  int w = S(b->w), h = S(b->h), small = w < h ? w : h;
  if (strstr(b->shape, "pill")) return CreateRoundRectRgn(0, 0, w + 1, h + 1, small, small);
  if (strstr(b->shape, "round")) return CreateRoundRectRgn(0, 0, w + 1, h + 1, S(16), S(16));
  if (strstr(b->shape, "star")) {
    static const int sx[] = {50, 62, 98, 69, 79, 50, 21, 31, 2, 38};
    static const int sy[] = {0, 35, 35, 57, 91, 70, 91, 57, 35, 35};
    POINT p[10];
    for (int i = 0; i < 10; i++) { p[i].x = sx[i] * w / 100; p[i].y = sy[i] * h / 91; }
    return CreatePolygonRgn(p, 10, WINDING);
  }
  return CreateRectRgn(0, 0, w, h);
}

extern const Window windows[];
extern const int window_count;
static const Window *live; /* the pages on screen: replaced on hot reload */
static int pages;
extern const COLORREF start_background;
static COLORREF background, declared; /* on screen now / written in the .ez file */

static void paint(COLORREF colour) { background = colour; InvalidateRect(app, 0, TRUE); }

/* The canvas is the maximized window, made larger if a button lies outside it. */
static SIZE canvas(void) {
  SIZE c = { MulDiv(GetSystemMetrics(SM_CXFULLSCREEN), 96, dpi), MulDiv(GetSystemMetrics(SM_CYFULLSCREEN), 96, dpi) };
  for (int p = 0; p < pages; p++)
    for (int i = 0; i < live[p].count; i++) {
      const Button *b = &live[p].buttons[i];
      int w = 2 * abs(b->x) + b->w + 20, h = 2 * abs(b->y) + b->h + 20;
      if (w > c.cx) c.cx = w;
      if (h > c.cy) c.cy = h;
    }
  return c;
}

/* Positions follow the window's size; button and text sizes stay the same.
   Returns the left or top edge, kept inside the window. */
static int place(int room, int offset, int design, int size) {
  int at = room / 2 + MulDiv(offset, room, design) - size / 2;
  if (at + size > room) at = room - size;
  return at < 0 ? 0 : at;
}

/* (0, 0) is the centre of the window, +y is up, higher z is drawn on top. */
static void remember(void);

/* On resize, move the buttons that already exist. All moves happen in one go. */
static void layout(void) {
  const Window *win = &live[current];
  SIZE c = canvas();
  RECT r;
  HDWP moves = BeginDeferWindowPos(win->count);
  GetClientRect(app, &r);
  for (int i = 0; i < win->count && moves; i++) {
    const Button *b = &win->buttons[i];
    HWND h = GetDlgItem(app, 100 + i);
    if (h) moves = DeferWindowPos(moves, h, 0, place(r.right, b->x, c.cx, S(b->w)), place(r.bottom, -b->y, c.cy, S(b->h)), 0, 0,
                                  SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
  }
  if (moves) EndDeferWindowPos(moves);
}

static void show(void) {
  const Window *win = &live[current];
  HWND child;
  RECT r;
  while ((child = GetWindow(app, GW_CHILD))) DestroyWindow(child);
  remember();
  SetWindowTextA(app, win->title);
  GetClientRect(app, &r);
  SIZE c = canvas();
  for (int z = -100000; z <= 100000; z++)
    for (int i = 0; i < win->count; i++) {
      const Button *b = &win->buttons[i];
      if (b->z != z) continue;
      HWND h = CreateWindowA("BUTTON", b->label, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | BS_OWNERDRAW,
        place(r.right, b->x, c.cx, S(b->w)), place(r.bottom, -b->y, c.cy, S(b->h)), S(b->w), S(b->h), app, (HMENU)(INT_PTR)(100 + i), 0, 0);
      SetWindowRgn(h, shape_of(b), TRUE);
      SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
  InvalidateRect(app, 0, TRUE);
}

static int is_full;

/* F11: borderless over the current monitor, and back to where it was. */
static void toggle_full(void) {
  static WINDOWPLACEMENT before = { sizeof(WINDOWPLACEMENT) };
  static LONG_PTR style;
  is_full = !is_full;
  if (is_full) {
    MONITORINFO m = { sizeof(MONITORINFO) };
    GetWindowPlacement(app, &before);
    style = GetWindowLongPtrA(app, GWL_STYLE);
    GetMonitorInfoA(MonitorFromWindow(app, MONITOR_DEFAULTTOPRIMARY), &m);
    SetWindowLongPtrA(app, GWL_STYLE, style & ~(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE));
    SetWindowPos(app, HWND_TOP, m.rcMonitor.left, m.rcMonitor.top, m.rcMonitor.right - m.rcMonitor.left, m.rcMonitor.bottom - m.rcMonitor.top, SWP_FRAMECHANGED);
  } else {
    SetWindowLongPtrA(app, GWL_STYLE, style);
    SetWindowPlacement(app, &before);
    SetWindowPos(app, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
  }
}

static int ready;

/* Under --watch, remember the window so a reload reopens it where it was. */
static void remember(void) {
  const char *path = getenv("EZ_STATE");
  WINDOWPLACEMENT p = { sizeof(WINDOWPLACEMENT) };
  FILE *f;
  if (!ready || is_full || !path || !GetWindowPlacement(app, &p) || !(f = fopen(path, "wb"))) return;
  fwrite(&p, sizeof p, 1, f);
  fwrite(&current, sizeof current, 1, f);
  fclose(f);
}

static void restore(void) {
  const char *path = getenv("EZ_STATE");
  WINDOWPLACEMENT p;
  int page;
  FILE *f = path ? fopen(path, "rb") : 0;
  if (f && fread(&p, sizeof p, 1, f) == 1 && fread(&page, sizeof page, 1, f) == 1) {
    if (page >= 0 && page < pages) current = page;
    SetWindowPlacement(app, &p);
  }
  if (f) fclose(f);
  ready = 1;
}

typedef const Window *(*Attach)(HWND, HFONT, int, int *, COLORREF *);

/* A rebuilt program, loaded as a DLL, borrows the open window. */
__declspec(dllexport) const Window *ez_attach(HWND host, HFONT f, int d, int *count, COLORREF *colour) {
  app = host; font = f; dpi = d; *count = window_count; *colour = start_background;
  return windows;
}

/* Under --watch, the compiler writes the newest DLL's path to this file. */
static void reload(void) {
  static char loaded[1024];
  char path[1024] = "";
  const char *note = getenv("EZ_RELOAD");
  FILE *f = note ? fopen(note, "r") : 0;
  if (!f) return;
  if (!fgets(path, sizeof path, f)) path[0] = 0;
  fclose(f);
  if (!path[0] || !strcmp(path, loaded)) return;
  HMODULE dll = LoadLibraryA(path);
  Attach attach = dll ? (Attach)(void *)GetProcAddress(dll, "ez_attach") : 0;
  if (!attach) return;
  strcpy(loaded, path);
  /* Old DLLs stay loaded: one of their functions may still be running. */
  COLORREF colour;
  live = attach(app, font, dpi, &pages, &colour);
  /* A colour set by a button survives reloads unless the file's colour changed. */
  if (colour != declared) paint(declared = colour);
  if (current >= pages) current = 0;
  show();
}

static LRESULT CALLBACK app_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
  if (msg == WM_COMMAND && LOWORD(wp) >= 100) { PostMessageA(h, WM_APP, LOWORD(wp) - 100, 0); return 0; }
  /* Keep (0, 0) in the centre when the window changes size. */
  if (msg == WM_SIZE && h == app && wp != SIZE_MINIMIZED) { layout(); remember(); return 0; }
  if (msg == WM_EXITSIZEMOVE) { remember(); return 0; }
  if (msg == WM_APP) { if ((int)wp < live[current].count) live[current].buttons[wp].click(); return 0; }
  if (msg == WM_APP + 1) { if ((int)wp < pages) { current = (int)wp; show(); } return 0; }
  if (msg == WM_APP + 2) { paint((COLORREF)wp); return 0; }
  if (msg == WM_ERASEBKGND) {
    RECT all;
    HBRUSH brush = CreateSolidBrush(background);
    GetClientRect(h, &all);
    FillRect((HDC)wp, &all, brush);
    DeleteObject(brush);
    return 1;
  }
  if (msg == WM_TIMER) { reload(); return 0; }
  if (msg == WM_DRAWITEM) {
    DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
    const Button *b = &live[current].buttons[d->CtlID - 100];
    COLORREF c = b->colour;
    if (d->itemState & ODS_SELECTED) c = RGB(GetRValue(c) * 3 / 4, GetGValue(c) * 3 / 4, GetBValue(c) * 3 / 4);
    HBRUSH brush = CreateSolidBrush(c);
    FillRect(d->hDC, &d->rcItem, brush);
    DeleteObject(brush);
    SelectObject(d->hDC, font);
    SetBkMode(d->hDC, TRANSPARENT);
    SetTextColor(d->hDC, GetRValue(c) * 3 + GetGValue(c) * 6 + GetBValue(c) > 1400 ? RGB(0, 0, 0) : RGB(255, 255, 255));
    DrawTextA(d->hDC, b->label, -1, &d->rcItem, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    return TRUE;
  }
  if (msg == WM_DESTROY) { PostQuitMessage(0); return 0; }
  return DefWindowProcA(h, msg, wp, lp);
}

int WINAPI WinMain(HINSTANCE inst, HINSTANCE prev, LPSTR cmd, int n) {
  MSG msg;
  WNDCLASSA c = {0};
  if (ez_dpi) {
    SetProcessDPIAware();
    HDC screen = GetDC(0);
    dpi = GetDeviceCaps(screen, LOGPIXELSX);
    ReleaseDC(0, screen);
  }
  font = CreateFontA(-S(14), 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, "Segoe UI");
  c.hInstance = inst;
  c.hCursor = LoadCursor(0, IDC_ARROW);
  c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
  c.hIcon = LoadIconA(inst, MAKEINTRESOURCEA(1)); /* "app icon:", or none */
  c.lpfnWndProc = app_proc; c.lpszClassName = "ez_app"; RegisterClassA(&c);
  c.lpfnWndProc = ask_proc; c.lpszClassName = "ez_ask"; RegisterClassA(&c);
  app = CreateWindowA("ez_app", "", (ez_full ? WS_OVERLAPPEDWINDOW : WS_OVERLAPPEDWINDOW & ~(WS_THICKFRAME | WS_MAXIMIZEBOX)) | WS_VISIBLE | WS_CLIPCHILDREN, S(100), S(100), S(600), S(420), 0, 0, inst, 0);
  live = windows;
  background = declared = start_background;
  pages = window_count;
  {
    SIZE c = canvas();
    RECT r = { 0, 0, S(c.cx) * 65 / 100, S(c.cy) * 65 / 100 };
    AdjustWindowRect(&r, GetWindowLongA(app, GWL_STYLE), FALSE);
    SetWindowPos(app, 0, 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER);
  }
  restore();
  show();
  if (getenv("EZ_RELOAD")) SetTimer(app, 1, 30, 0);
  while (GetMessageA(&msg, 0, 0, 0) > 0) {
    if (ez_full && msg.message == WM_KEYDOWN && (msg.wParam == VK_F11 || (msg.wParam == VK_ESCAPE && is_full))) { toggle_full(); continue; }
    TranslateMessage(&msg); DispatchMessageA(&msg); }
  return 0;
}