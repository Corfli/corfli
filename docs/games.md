# Games

The `corgame` module is for games and anything else drawn pixel by pixel:
a window, a picture you draw into, the keys and the mouse, and a steady
number of pictures a second. If you know pygame, it will feel familiar.

```text
$ corfli add corgame
```

```corfli-part
include modules/corgame

g := game_open(320, 200, "My game", zoom = 3)
x := 150
while g.running() {
    if g.key("left") { x -= 2 }
    if g.key("right") { x += 2 }
    g.fill(rgb(20, 20, 40))
    g.rect(x, 170, 20, 20, rgb(255, 200, 0))
    g.text("arrows move the box", 4, 4, rgb(255, 255, 255))
    g.show()
    g.tick(60)
}
```

`game_open(width, height, title)` opens a window that many pixels big.
`zoom = 3` shows every pixel three times as big, for the blocky look of
small pictures. The loop runs once per picture: `running()` takes in what
happened (and is false once the window is closed), you draw, `show()` puts
the picture in the window, and `tick(60)` waits so that it happens 60
times a second.

Some [games made with it](/games/) run right on this site.

## Drawing

Colors are made with `rgb(red, green, blue)`, each from 0 to 255. Places
are counted from the top left corner: `x` to the right, `y` down.

| | |
|---|---|
| `g.fill(c)` | the whole picture one color |
| `g.pixel(x, y, c)` | one pixel |
| `g.rect(x, y, w, h, c)` | a filled box; `g.box(...)` is its outline |
| `g.line(x1, y1, x2, y2, c)` | a line |
| `g.circle(x, y, r, c)` | a filled circle; `g.ring(...)` is its outline |
| `g.triangle(x1, y1, x2, y2, x3, y3, c)` | a filled triangle |
| `g.text(s, x, y, c, size)` | text; a letter is 6 by 11 pixels at size 1 |
| `g.draw(image, x, y, scale)` | an image (see below) |
| `g.get(x, y)` | the color at a place |

Drawing outside the picture is fine: what doesn't fit is left out.

An image is made from rows of letters, with a color for each letter (-1
for see-through):

```corfli-part
ship := sprite([
    "..#..",
    ".###.",
    "#####",
], ".#", [-1, rgb(200, 210, 235)])
g.draw(ship, 100, 80, 2)
```

## Keys and the mouse

| | |
|---|---|
| `g.key("left")` | is the key held down? |
| `g.pressed("space")` | did it go down since the last round? (once per press) |
| `g.mouse_x`, `g.mouse_y` | where the mouse is, in the picture's pixels |
| `g.mouse_down`, `g.clicked` | the button is held; it went down since the last round |

Keys are named by what's on them: `"a"` to `"z"`, `"0"` to `"9"`,
`"left"` `"right"` `"up"` `"down"`, `"space"` `"enter"` `"escape"` `"tab"`
`"backspace"` `"shift"` `"ctrl"`.

## Time

`g.tick(fps)` waits so the loop runs `fps` times a second. `g.dt` is how
long the last round took, in seconds: move things by `speed * g.dt` and
they go the same speed on a slow computer. `g.frame` counts the rounds.

In a web page `tick` waits for the screen's own next frame, so a game at
60 rounds a second shows one picture per frame of a 60 Hz screen, none
twice and none skipped. The page stops giving frames to a tab that isn't
showing, so a game in a hidden tab stands still.

The page that `corfli build --wasm` writes has a **Full screen** button:
the picture grows to fill the screen, keeping its shape, and Esc brings
it back.

The [sandbox](/sandbox/) runs games too, with nothing installed: a
program that calls `game_open` there gets a **Display** tab next to its
output.

## Linux, Windows, the web and handhelds

The same file runs on all of them, and draws exactly the same pixels.

```text
$ corfli build                 a program that opens a window (Linux here)
$ corfli build -w              the same for Windows
$ corfli build --wasm          for the web: out/game.html
$ corfli build -t handheld     a retro handheld's app folder (muOS, Knulli, ROCKNIX)
```

`corfli build --wasm` writes `game.html` next to the `.wasm`: the whole
game in one page, which opens in a browser from the disk and can be put
on any site as it is.

Everything is drawn by the module itself, into a list of pixels
(`g.pixels`): there's no graphics library under it, no DirectX and no
OpenGL. On Linux the finished picture is sent to the X server, on Windows
it goes to the window with one GDI call, and on the web the page's canvas
takes the same drawing calls (see `unsafe web` in
[Talking to the system](system)). With no X display (a handheld, a
text console) it goes to the framebuffer, `/dev/fb0`, made as big as fits
the screen, and the buttons are keys: see
[Retro handhelds](tool#retro-handhelds).

## Good to know

- `game_open(..., headless = true)` makes no window: drawing works all the
  same, and `g.checksum()` gives a number for the picture. That's how the
  module is tested.
- The font has the letters of English; other letters are left out.
- No sound yet.
