bobamanager 1.1.0

Run bobamanager.exe. There's nothing to install. Windows may warn that it
doesn't recognize the app, because it isn't signed: More info > Run anyway.
If there's no such choice, Smart App Control is on. It blocks every unsigned
app and can't make an exception for one. It's under Windows Security > App &
browser control, and switching it off lowers your protection for all apps.

CPU temperature
  Processors only hand it to a driver. AMD Ryzen has been tried; Intel and
  older AMD support is new and not tested. Click "Show temp" on the CPU box:
  install PawnIO (official edition), then reopen as admin from there. From
  then on Windows asks for permission each time you open bobamanager. Say no
  once and it stops asking.
  It shows the average over each update, because the sensor follows the
  hottest spot on the chip, which can jump by 40 degrees within a second.
  FACEIT's anti-cheat blocks PawnIO, so skip this if you play there.
  If you do use it, keep bobamanager.exe where only an admin can replace it,
  like C:\Program Files, since it then runs as one.

Good to know
  Layout, beside Theme, rearranges the window: Compact, or Full with tasks
  beside the sensors. Full needs a window at least 820 wide.
  Point at a chart to see that moment: load and temperatures, as they were.
  History keeps recording while the window is minimized or behind a game.
  Click a column to sort by it. The list keeps its order while you move over
  it, so nothing jumps away from under the pointer.
  Click the x2 or x14 beside a name to see its single processes, what each is
  for, and to end just one of them. A double-click on the row does the same.
  Right-click a task for "Open file location".
  Right-click the title bar for "Always on top".

Keys
  1 2 3 4       sort by CPU, RAM, GPU, Combined
  Up / Down     pick a task, or type the start of its name or file
  Right / Left  show its processes, or put them away
  Menu key      the same menu as a right click
  Delete        end it. Asks first, and Enter alone means Cancel.
  Ctrl          hold to freeze the order
  F5            update now
  F12           copy a sensor report, handy if a reading is missing

Combined is the plain average of an app's CPU, RAM and GPU share.
A dash in the GPU column means Windows won't say.

Settings live in %APPDATA%\bobamanager\settings.txt

Source code
  https://github.com/bobawhy/bobamanager

Licenses
  bobamanager is under the MIT license (LICENSE.txt). It carries the Geist
  fonts (SIL Open Font License), three PawnIO modules (LGPL 2.1,
  source at github.com/namazso/PawnIO.Modules) and a few Rust libraries.
  Details in the licenses folder.
