<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="bobamanager icon">
</p>

<h1 align="center">bobamanager</h1>

<p align="center">
  A small, quiet system monitor for Windows written in rust.<br>
</p>

![bobamanager's main window](docs/screenshot.png)

<p align="center"><sub>Screenshots show sample data.</sub></p>

## What it does

- GPU, CPU and RAM use, GPU and CPU temperature, VRAM, and a bar per thread.
- A minute of history. Point at a chart to see that moment.
- Heaviest tasks, sorted by CPU, RAM, GPU or Combined (the average of the three).
- Open a program to see each of its processes, what each is for, and end just one.
- Six themes.
- Two layouts, **Compact** and **Full**, picked beside the theme.
- One exe of about 1 MB. Nothing to install, and no network code.

## Compared with Task Manager

| | Task Manager | bobamanager |
| --- | ---: | ---: |
| CPU | 0.10% | under 0.01% |
| RAM (private working set) | 56.8 MB | 3.2 MB |

One 60-second reading on a Ryzen 5 7600X, with both open. Your numbers will vary.

**Download** `bobamanager-1.1.0-windows-x64.zip`, unzip it and run `bobamanager.exe`.
64-bit Windows 10 or 11. The exe isn't code-signed, so Windows may warn you: **More info > Run anyway**.

_CPU temperature needs PawnIO (see the readme)._

## Download

1. Get `bobamanager-x.y.z-windows-x64.zip` from [Releases](../../releases/latest).
2. Unzip it and run `bobamanager.exe`.

The exe isn't code-signed, so Windows may say it doesn't recognize the app:
**More info > Run anyway**. Smart App Control blocks every unsigned app and
can't make an exception for one.

You need 64-bit Windows 10 or 11.

## CPU temperature

A processor hands its temperature to nothing but a driver. AMD Ryzen is the
one that has been tried. Intel and older AMD processors are new in 1.1.0 and
**not tested**.

1. Click **Show temp** on the CPU box.
2. Install [PawnIO](https://pawnio.eu) (official edition).
3. Reopen bobamanager as admin from the same panel.

After that, Windows asks for permission each time you open it. Say no once and
it stops asking.

The number is the average over each update, because the sensor follows the
hottest spot on the chip, which can jump by 40 degrees within a second.

- FACEIT's anti-cheat blocks PawnIO, so skip this if you play there.
- If you use it, keep `bobamanager.exe` somewhere only an admin can replace it,
  such as `C:\Program Files`, since it then runs as one.

## Opening programs

![A program opened to show its processes](docs/processes.png)

Click the `×6` beside a name, or double-click the row. Right-click a task for
**Open file location**, and the title bar for **Always on top**.

## Themes

![The six themes](docs/themes.png)

## Keys

| Key | What it does |
| --- | --- |
| `1` `2` `3` `4` | Sort by CPU, RAM, GPU, Combined |
| `Up` `Down` | Pick a task (or type the start of its name) |
| `Right` `Left` | Show or hide its processes |
| `Menu` | Same menu as a right click |
| `Delete` | End it. Asks first, and `Enter` alone cancels |
| `Ctrl` | Hold to freeze the order |
| `F5` | Update now |
| `F12` | Copy a sensor report, handy if a reading is missing |

A dash in the GPU column means Windows won't say. Settings are kept in
`%APPDATA%\bobamanager\settings.txt`.

## Building it

Install [Rust](https://rustup.rs), then:

```
cargo build --release
```

The app lands in `target\release\bobamanager.exe`.

| | |
| --- | --- |
| `cargo test` | runs the tests |
| `cargo run --example preview -- out.png` | draws the window with sample data |
| `python tools/package.py` | builds the release zip into `dist` |
| `tools/make_icon.py` | draws the icon (see the top of the file) |

Colors are in `src/theme.rs`, layout in `src/ui.rs`, sensors in `src/win/`.

## License

[MIT](LICENSE). It carries the Geist fonts, PawnIO modules and a few Rust
libraries under their own terms: see [THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES.md).
