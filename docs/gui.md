# Windows and buttons

The `gui` module opens a window with frames, labels, buttons, sliders,
checkboxes and text boxes. It draws every pixel itself, so a window looks the same on
Windows and Linux: same letters, same sizes, same colors, down to the
pixel.

```text
$ corfli add gui
  added modules/gui/  (gui.cfl, example.cfl, font.cfl, x11.cfl, win32.cfl, bytes.cfl)
```

```corfli-part
include modules/gui

ui := Gui(title = "Shop", width = 360, height = 200)
title := ui.label("title", "Welcome", x = 20, y = 20, style = Style.big)
buy := ui.button("buy", "Buy", x = 20, y = 70)
count := 0
while ui.next() {
    if ui.clicked(buy) {
        count += 1
        ui.text(title, "Bought {count}")
    }
}
```

`ui.next()` draws what changed, then waits until something happens: a
click, a key, the mouse moving. It doesn't use the processor while it
waits. It gives `false` once the window is closed, which ends the loop.
`ui.next(wait_ms = 100)` stops waiting after 100 ms, for a loop that also
has other things to do.

## Parts

Each maker gives back the part, to keep in a variable. `ui.get("buy")`
finds a part by its name too.

| maker | makes |
|---|---|
| `ui.frame(name, x, y, w, h)` | a box with a border, to put parts in |
| `ui.label(name, text, x, y)` | text |
| `ui.button(name, text, x, y)` | a button |
| `ui.slider(name, low, high, value, x, y, w)` | a value to drag, from `low` to `high` |
| `ui.checkbox(name, text, checked, x, y)` | a box to tick |
| `ui.textbox(name, text, hint, x, y, w)` | a box to type in; `hint` shows in gray while it's empty |
| `ui.dropdown(name, options, selected, x, y, w)` | one of `options` (a `string[]`), picked from a list that opens on a click |
| `ui.group(name, layout, spacing)` | a frame with no background or border, to arrange parts |

`x` and `y` count from the top left of the window, or of the frame named
by `parent = "box"`: a part inside a frame moves with it and is cut off at
its edges. A width or height left out fits the text. Every value has a
name, so give only the ones you need, in any order:
`ui.button("ok", "OK", y = 40, w = 120, parent = "box")`.

## Arranging parts

A frame (or group) can place its parts itself, in the order they're made:

```corfli-part
box := ui.frame("box", x = 12, y = 12, layout = Layout.column, spacing = 8, padding = 14, fill = true)
ui.label("title", "Settings", parent = "box", style = Style.big)
ui.textbox("name", hint = "Your name", parent = "box")
row := ui.group("row", layout = Layout.row, parent = "box")
ui.button("save", "Save", parent = "row")
ui.button("cancel", "Cancel", parent = "row")
```

A frame made with `scroll = Scroll.vertical` (and a height) can hold more than fits
in it: the mouse wheel scrolls it, and so does its scrollbar (drag the
thumb, or click above or below it for a page). A text box `Tab` goes to
is scrolled into view. `ui.scroll_of(frame)` is how far down it is, and
`ui.set_scroll(frame, y)` scrolls it there.

```corfli-part
songs := ui.frame("songs", x = 12, y = 12, w = 240, h = 300, layout = Layout.column, padding = 6, fill = true, scroll = Scroll.vertical)
for name in names {
    ui.button(name, name, parent = "songs")
}
```

`Layout.column` puts them one under the other, `Layout.row` side by side,
`spacing` apart and `padding` in from the frame's border; `fill = true`
stretches them across (a column's to its width, a row's to its height). A
frame made without a width or height takes the size of what's in it, and
grows and shrinks with it: a longer text, a part hidden or removed. Their
own `x` and `y` don't count in a layout; in a frame without one
(`Layout.free`, the frame's default) they do.

## Text boxes

Clicking a text box gives it the keys (`Tab` goes to the next one,
`Shift+Tab` back, `ui.focus_on(box)` picks one). It takes letters,
`Backspace`, `Delete`, the arrows, `Home` and `End`; with `Ctrl` the arrows
jump a word and `Backspace` and `Delete` take a word. `ui.changed(box)` is
true after the text changed, `ui.submitted(box)` after `Enter`, and
`ui.text_of(box)` is what's in it.

Text is selected with `Shift` and the arrows (or `Home` and `End`), by
dragging the mouse across it, with a double click (a word), a triple click
(all of it) or `Ctrl+A`. `Ctrl+C`, `Ctrl+X` and `Ctrl+V` copy, cut and
paste, with the system's clipboard, so text goes to and from other
programs; typing replaces what's selected.

| call | does |
|---|---|
| `ui.selection(box)` | what's selected (`""` if nothing is) |
| `ui.select(box, 0, 5)` | selects letters 0 up to 5 |
| `ui.copy("text")` | puts text on the clipboard |

## Dropdowns

A click on a dropdown opens its list, under it (or over it when there's
more room there); a click on a row picks it, and a click anywhere else
closes the list. A long list scrolls with the mouse wheel. With the keys
(`Tab` goes to dropdowns too), up and down change the choice, and
`Enter` or `Space` opens the list, where up and down move, `Enter` picks
and `Escape` closes it. `ui.value(p)` is the chosen option's number,
`ui.text_of(p)` its text, `ui.changed(p)` says it changed, and
`ui.set_value(p, 2)` and `ui.set_options(p, ["a", "b"])` change it.

## Letters

gui has the letters of English and of most of Western Europe (é, ñ, ü, ß,
Æ...), Hebrew, and `– — ‘ ’ “ ” • … € ₪`; others show as `?`. Hebrew is
written right to left, with words and numbers in it left to right, the
way Unicode says (simplified: Hebrew and Latin text, numbers, brackets);
a text box with Hebrew in it starts at its right edge, and its arrows go
the other way. Letters typed on a Hebrew keyboard layout arrive as Hebrew,
on Linux and on Windows.

## What happened

Every kind of part can be asked:

| question | true when |
|---|---|
| `ui.clicked(p)` | it was pressed and let go on, since the last `next()` |
| `ui.held(p)` | the mouse button is down on it now |
| `ui.hovered(p)` | the mouse is over it now |
| `ui.changed(p)` | the user changed its value since the last `next()` |

```corfli-part
if ui.clicked(buy) {
    print("bought")
}
while ui.held(buy) {
    print("still holding")
}
if ui.changed(volume) {
    print("volume is {ui.value(volume)}")
}
```

`held` and `hovered` take in what the mouse did just now, so a `while` on
them ends when the button is let go or the mouse moves away.

`ui.value(slider)` is a slider's value, `ui.checked(box)` a checkbox's.
`ui.keys` is the keys pressed since the last `next()`: letters as they're
typed (`"a"`, `"A"`, `"?"`, `"ש"`), the others as words (`"enter"`,
`"backspace"`, `"escape"`, `"left"`, `"f1"`...), and with Ctrl held as
`"ctrl+a"`. A key that's a word comes with what's held in front:
`"shift+left"`, `"ctrl+right"`, `"ctrl+shift+end"`. `ui.key` is the last
one.
`ui.mouse_x` and `ui.mouse_y` are where the mouse is.

## Changing parts

| call | does |
|---|---|
| `ui.text(p, "Hi")` | new text |
| `ui.move(p, x, y)`, `ui.size(p, w, h)` | a new place or size |
| `ui.show(p, false)` | hides it (and what's in it) |
| `ui.enable(p, false)` | grays it out; it takes no clicks |
| `ui.colors(p, back = c, text = c, line = c)` | its own colors (`-1`: the theme's) |
| `ui.style(p, Style.bold)` | `Style.normal`, `Style.bold` or `Style.big` letters |
| `ui.align(p, Align.center)` | text to the `left`, `center` or `right` |
| `ui.set_value(p, 5)`, `ui.set_checked(p, true)` | a slider's or checkbox's value |
| `ui.remove(p)` | removes it, and what's in it |

`ui.text_of(p)` and `ui.name_of(p)` read a part back. A change draws only
the part it touches: changing a label and showing it takes about 20
microseconds.

Colors are `0xRRGGBB` numbers, or `rgb(r, g, b)`. The colors every part
starts with come from `ui.theme`; `ui.set_theme(t)` changes them all at
once, with a `Theme(...)` of your own (its colors have names: `window`,
`text`, `button`, `accent`, `selection`...) or `dark_theme()`.

## The window

`Gui(...)` takes the window's `title`, `width` and `height`, and these
options:

| option | the window is |
|---|---|
| `on_top = true` | above other windows |
| `borderless = true` | without a title bar and border |
| `title_bar = false` | without the bar at the top, but with its border (and resizable, unless the size is fixed) |
| `fixed_size = true` | not resizable |
| `minimize_button = false`, `maximize_button = false` | without that button on its title bar |
| `min_width = 300`, `min_height = 200` | never made smaller than that |
| `max_width = 800`, `max_height = 600` | never made bigger than that |
| `centered = true` | in the middle of the screen |
| `window_x = 100`, `window_y = 50` | there, from the screen's top left corner |
| `maximized = true` | as big as the screen allows |
| `drag_anywhere = true` | moved by dragging any spot that isn't a button, slider, checkbox or text box (handy without a title bar) |
| `opacity = 0.9` | see-through (0 to 1) |
| `click_through = true` | not in the way of clicks: they go to what's behind it |
| `scaling = Scaling.sharp` | drawn sharp on a scaled screen (see below) |

Without them the window has a title bar with all its buttons, can be
resized to any size, and opens where the system puts it.

| call | does |
|---|---|
| `ui.set_title("Shop")` | a new title |
| `ui.move_window(x, y)` | moves the window |
| `ui.set_min_size(w, h)`, `ui.set_max_size(w, h)` | new size limits (`0`: none) |
| `ui.set_title_bar(false)`, `ui.set_on_top(true)`, `ui.set_borderless(...)`, `ui.set_fixed_size(...)`, `ui.set_opacity(...)`, `ui.set_click_through(...)` | the options, on an open window |
| `ui.close()` | closes the window: `ui.next()` gives `false` from then on |

The `set_` calls for options give back `false` when the system can't do
it, and `ui.error` says why: a see-through window on Linux needs a
compositor (most desktops have one), and letting clicks through needs
the X server's SHAPE extension (all common ones have it). On Linux the
window manager decides in the end: most follow what the window asks for.

### Scaled screens

On a screen set to 125%, 150% or 200%, the system makes a window bigger
by stretching its picture, which blurs it a little. With
`Gui(scaling = Scaling.sharp)` gui draws for the screen's real pixels
instead: everything keeps its size in gui's pixels (`ui.width`, the
places and sizes you give), the picture gets as many more as the scale
asks (`ui.scale`, in percent; `ui.pic_w` and `ui.pic_h`), and the letters
are made for that size, so they're sharp. On Windows the scale is the
screen's (and changes when the window moves to a screen scaled
differently); on Linux it's the desktop's `Xft.dpi`. It takes the letters
at twice the size into the program, 30 to 45 KB a style, so it's left
out unless you ask for it. Headless, `Gui(headless = true, scaling =
Scaling.sharp, scale = 150)` draws at 150%.

## Seeing what's there

`print(ui.report())` lists every part, with where it is and its text, and
how drawing has gone (how many times, how long). `ui.save("shot.ppm")`
writes the window's picture to a file.

`Gui(headless = true)` draws without a window, for tests: `ui.draw()`
draws what changed, `ui.click_at(x, y)` clicks there, `ui.scroll_at(x, y,
n)` turns the mouse wheel n notches there (down when n is more than 0),
and the whole picture is in `ui.pixels`. Two runs, on Windows and on Linux, give the same pixels.

## A program gets only what it uses

A program that makes only labels and buttons has no frame, slider,
checkbox or text box code in it, and only the letters of the styles it
uses: corfli leaves out what a program can't reach (see
[Modules](modules)). A window with a few labels and buttons is about 78 KB
on Windows and 95 KB on Linux; the shop in `example.cfl` (text boxes,
sliders, checkboxes, frames) about 133 and 152 KB. Dropdowns, frames that
scroll, the clipboard and sharp scaling come only with programs that use
them. A Windows program has none of the Linux code and the other way
around (`if os == "windows"` is decided while compiling).

## How it works

gui keeps the window's picture (`ui.pixels`, one `0xRRGGBB` number per
pixel) and draws into it itself, with the letters of DejaVu Sans that come
in `font.cfl`. It only hands the finished picture to the system: on Linux
it speaks the X11 protocol to the X server itself, with no library
(`x11.cfl`; Wayland desktops run it through XWayland); on Windows it calls
user32 and gdi32 (`win32.cfl`). Both are Corfli code in your project, so
you can change them too.

Only what changed is drawn again, and only those rows go to the screen.
A small window with a label is on the screen about half a millisecond
after the program starts (0.5 ms on Linux, 0.7 ms on Windows); drawing a
whole 800x600 window with 500 buttons takes about 2 ms.

With a window, `ui.pixels` holds only a band of rows (about 32,000
pixels): gui draws the window a band at a time, so a maximized window
takes no more memory than a small one. The shop in `example.cfl` uses
about 0.9 MB on Windows (what Task Manager shows), less than the same
window written in C with its whole picture kept; most of that is Windows'
own. `ui.save(...)` draws the whole picture for the moment it needs it.

Dragging a window's edge resizes it as the mouse moves, with the parts
drawn in their new places all the way (on Windows gui does the resizing
itself: Windows' own resizing would stop the program until the mouse is
let go).

Limits for now: frames scroll only up and down, and only the letters
above.
