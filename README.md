<div align="center">

<img src="package/content/Assets/logo.png" width="88" alt="PixelPerch's logo">

# PixelPerch

**A Dynamic Island, a glass dock, and its own Start, Search and Alt+Tab for Windows 11 and 10.<br>One 3 MB file, written in Rust.**

[![Latest release](https://img.shields.io/github/v/release/Rover1218/PixelPerch)](https://github.com/Rover1218/PixelPerch/releases/latest)
[![Stars](https://img.shields.io/github/stars/Rover1218/PixelPerch?style=flat&color=EAB308)](https://github.com/Rover1218/PixelPerch/stargazers)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
![Windows 11 and 10, x64 and ARM64](https://img.shields.io/badge/Windows-11%20%7C%2010%20%C2%B7%20x64%20%7C%20ARM64-0078D4)
[![Discord](https://img.shields.io/badge/Discord-join%20us-5865F2?logo=discord&logoColor=white)](https://discord.gg/HwNubv9J5U)
[![CodeRabbit reviews](https://img.shields.io/coderabbit/prs/github/Rover1218/PixelPerch?label=CodeRabbit%20reviews&color=FF570A)](https://www.coderabbit.ai)

### [⬇ Download](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup.exe) · [Microsoft Store](https://apps.microsoft.com/detail/9P2959VB9726) · [What's new](https://github.com/Rover1218/PixelPerch/releases/latest)

![Start opens from the dock, Search finds an app as it is typed, live windows glide past with Alt+Tab, and the island opens with music and a reminder](docs/pictures/film.webp)

</div>

PixelPerch sits at the top of your screen as a small pill with the time. Point
at it and it opens: music, search, clipboard history, notes, reminders, quick
settings and more. Switch on the rest if you like it, one by one: a glass dock
in the place of the taskbar, and a Start, a Search and an Alt+Tab of its own.

- **Light.** One file of 3 MB. With the island, the dock, Start, Search and
  Alt+Tab all on, Task Manager shows about 50 to 70 MB of memory, and next to
  no processor time while you don't use it.
- **Private.** No account and no tracking. What it keeps stays in one folder on
  your PC.
- **Out of the way.** It hides for games and fullscreen videos, and shrinks to
  a thin line over maximised windows. It can also hide completely until you
  point at it, which is good for OLED screens.
- **Yours to undo.** Everything beyond the island is off at first. Each part has
  a switch, and turned off it gives you Windows' own back.

<table>
<tr>
<td width="50%"><img src="docs/pictures/start.png" alt="Start: the time over your wallpaper, the song that plays, your pins, and what you opened last"></td>
<td width="50%"><img src="docs/pictures/dock-search.png" alt="Search: a bar in the middle of the screen that grows with what it finds"><br><img src="docs/pictures/alt-tab.png" alt="Alt+Tab: live windows glide past, the chosen one large in the middle"></td>
</tr>
</table>

**New in 1.4.3:** folders in Start, a search in Settings, a Liquid Glass theme, the
battery on the island, Persian and Italian, and more than 30 fixes, above all for
PCs with AMD graphics and for Windows 10. [All of it](https://github.com/Rover1218/PixelPerch/releases/latest)

<a href="https://discord.gg/HwNubv9J5U"><img src="docs/pictures/discord.png" alt="Join our Discord: get help, show your desktop, and build PixelPerch with us"></a>

> **Free here on GitHub, forever.** The Microsoft Store version costs a one-time
> **1.99 USD**. It is the same app with the same features and the same updates.
> The price is for the convenience: Microsoft checks and signs it, so Windows
> shows no warning, and the Store updates it for you.
>
> **The only official downloads are here on GitHub and in the Microsoft Store.**
> Other websites aren't ours.
>
> **On an older version?** Please update to 1.4.3. Versions before 1.4.1 have two
> security problems that are fixed since.
>
> **Updates come about once a week.** Issues and pull requests are looked at every
> 7 days. The [latest release](https://github.com/Rover1218/PixelPerch/releases/latest)
> is always the main, stable one.

## Contents

[Install](#install) · [The island](#the-island) · [The dock](#the-dock) ·
[File preview](#file-preview) · [Updates](#updates) · [Uninstall](#uninstall) ·
[What goes online](#what-goes-online) · [Your data](#your-data) ·
[Questions](#questions) · [Build it yourself](#build-it-yourself) · [Contributing](#contributing) ·
[Sponsors](#sponsors) · [Licence](#licence)

## Install

There are two ways. Pick one, not both: only one copy runs at a time, and each
has its own settings.

| Your PC | What to take |
|---|---|
| Windows 11 | the Microsoft Store, or [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup.exe) |
| Windows 11 on ARM (Snapdragon) | [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup-arm64.exe) |
| Windows 10, version 2004 or later | the same two: the Microsoft Store, or [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup.exe) |

<details>
<summary><b>What is different on Windows 10 and ARM64?</b></summary>

- **Windows 10** draws no blur behind windows like ours, so the glass is a
  see-through tint, and Settings has a plain background. The fonts and icons are
  Windows 10's own. The dock is the newest part there.
- **ARM64** is the same app, built for ARM processors. It updates itself with
  ARM's own file.
- Not sure which version you have? Press Win+R and type `winver`; the processor
  is in Windows Settings, System, About.

</details>

### From the Microsoft Store (1.99 USD)

Open [PixelPerch in the Microsoft Store](https://apps.microsoft.com/detail/9P2959VB9726)
and click **Get** or **Install**. Windows shows no warning, and the Store keeps
it up to date.

### With the setup file (free)

1. Download
   [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup.exe)
   (on ARM: [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-Setup-arm64.exe))
   and open it.
2. Windows may say "Windows protected your PC", because the file isn't signed
   with a paid certificate. Click **More info**, then **Run anyway**.
3. Choose a folder if you want another one, and click **Install**.
4. Windows asks for permission once. Say **Yes** if you want notifications in
   the island. With **No**, everything else still works, and you can allow it
   later in the Notifications tab.

That's all. PixelPerch starts right away, and again each time you sign in. You
can switch that off in Settings.

**Türkçe anlatım (video, 4,5 dakika):** [Ebrar Bigeç, kurulumdan kaldırmaya kadar PixelPerch'i gösteriyor](https://www.youtube.com/watch?v=YzYTLvBZ9Z8).
A guide in Turkish by Ebrar Bigeç: installing it, the island, the dock, themes and removing it.

<img src="docs/pictures/setup.png" width="520" alt="The setup window">

<details>
<summary><b>What is that one permission for?</b></summary>

Windows lets an app read notifications only if the app belongs to a *package*,
and takes a package only if it trusts the certificate that signed it.
PixelPerch carries a tiny package with its own certificate. Adding the
certificate to this PC's "Trusted People" needs an administrator's Yes. The key
behind the certificate signed this one package and was then destroyed, so
nothing else can be signed with it. Uninstalling takes both away again.

</details>

On PCs with **Smart App Control** switched on, Windows may block the setup
altogether, as it does with most small unsigned apps.

### Portable, without installing

Download
[PixelPerch-portable-x64.zip](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-portable-x64.zip)
(on ARM: [PixelPerch-portable-arm64.zip](https://github.com/Rover1218/PixelPerch/releases/latest/download/PixelPerch-portable-arm64.zip)),
unzip it anywhere and open `pixelperch.exe` inside. It is the same app: its
settings stay in a `data` folder beside it, and updates replace it where it is.

## The island

Point at the pill to open it. Right-click PixelPerch's icon near the clock for
Settings. Every tab can be switched on or off there, and the search box (Ctrl+F)
finds a setting on any page. PixelPerch speaks 16 languages: English, Deutsch,
Español, Français, Italiano, हिन्दी, 日本語, 한국어, Português (Brasil), Русский, Türkçe, Tiếng Việt, 简体中文, 繁體中文, עברית and فارسی. It follows
Windows, or pick one in **Settings, General**.

| | |
|---|---|
| **Music**: whatever plays on your PC, with a seek bar, volume and, if you like, synced lyrics, on the closed island too, where they can stay over maximised windows. A paused song can stay on the closed island too, and while nothing plays there are buttons to start something: add your own player in **Settings, Music**. When several apps have something playing, dots switch between them.<br>![Music](docs/pictures/music.png) | **Search** (Alt+Space): apps, settings and files. Windows' own tools such as Device Manager are found too, and an open app comes to the front. Paste a path, and Enter opens that file or folder; `*.pdf`, `report*` and `*invoice*` find files by a pattern. With nothing typed, the last 10 things you opened.<br>![Search](docs/pictures/search.png) |
| **AI**: ChatGPT, Claude, Gemini and others, one click away in your browser. Drag the tiles into your own order.<br>![AI](docs/pictures/ai.png) | **Calendar**: the month, and reminders. Write "call mum 6pm", and the island tells you then.<br>![Calendar](docs/pictures/calendar.png) |
| **Notes**: write something down. It is saved by itself.<br>![Notes](docs/pictures/notes.png) | **File shelf**: drop files on the island, go to another folder or app, and drag them out again.<br>![File shelf](docs/pictures/shelf.png) |
| **Widgets**: weather, your drives and a timer (+ adds your own minutes on top of its list, × takes them off).<br>![Widgets](docs/pictures/widgets.png) | **Wallpapers**: sections such as Calm, Nature and Space, cut to your screen. "Daily" brings a new one every day.<br>![Wallpapers](docs/pictures/wallpapers.png) |
| **Tools**: screenshots, and files into other formats.<br>![Tools](docs/pictures/tools.png) | **Task Manager**: what your PC is doing (the NPU too, if it has one), and an ✕ to end an app.<br>![Task Manager](docs/pictures/taskmgr.png) |
| **Screen time**: how long you used each app, today, in the last 7 days, and by month and year if you keep it longer than 2 weeks.<br>![Screen time](docs/pictures/screentime.png) | **Clipboard**: what you copied, to paste, pin, search or drag out.<br>![Clipboard](docs/pictures/clipboard.png) |
| **Notifications**: the same ones as in Windows' notification centre. A small count on the closed island says how many are new; click one to open its app, or swipe it aside. A button turns Windows' Do Not Disturb on and off; while it is on, nothing pops up.<br>![Notifications](docs/pictures/notifications.png) | **Quick Controls**: volume, brightness, Wi-Fi, Bluetooth, night light and more.<br>![Quick Controls](docs/pictures/controls.png) |

**Todo**: tasks to tick off. Write "pay rent friday" and it gets that day; overdue ones turn red, and done ones fold away under "3 done".

<img src="docs/pictures/todo.png" width="480" alt="Todo">

**Popups**: volume, brightness, microphone, Caps Lock, Bluetooth devices,
reminders and new notifications show in the island for a moment. A Wi-Fi
network joined or left, a Bluetooth device going away, and a new song with its
title, artist and cover can too: all three are off at first, in **Settings,
Popups**.

**Colours**: in **Settings, Appearance** there are several sets. "Wallpaper"
takes its colour from your desktop picture and changes with it. **Windows accent
colour** uses the one you picked in Windows, and **Opacity** sets how much of
what is behind shows through the island and the dock.

**Liquid Glass** is one of them: clearer glass with a line of light around its edge,
for the island, the dock, Start and Search. It looks best with Windows' own
**Transparency effects** on (Windows' Settings, Personalisation, Colours), which
blur what is behind it.

**When nothing is playing**, the closed island can show a clock, a thin line, an
empty pill, or nothing at all until you point at it (**Hidden**, good for OLED
screens). That is in **Settings** too.

**The closed clock** can be up to 150% bigger (**Settings, Appearance**), and show
the weekday, the date or only the time (**Settings, General**). On a laptop the
battery can stand beside it ("Battery on the island", off at first): green while it
charges, red when it is low. The clock can also stay while an app is in fullscreen.

**Over maximised windows** the island is a thin line, or stays as it is. A right-click
on the island switches that, as does **Settings, General**.

**Opening it**: point at the island, or click it if you prefer; a key can open
it from any app too. With two screens it can stay on the main one, on the other
one, or follow the mouse. Tabs open with a click, or when the pointer rests on them
(**Settings, Behaviour**, "Switch tabs by pointing").

**Drives** in Widgets open in File Explorer with a click.

*The pictures are drawn by the app itself with made-up content.*

### Keys

| Key | What it does |
|---|---|
| Alt+Space | Search. Enter opens, Ctrl+Enter shows the file's folder, Ctrl+Backspace deletes a word, Esc closes |
| Ctrl+Print Screen | Screenshot: drag over an area or click a window; Enter takes the whole screen, Esc nothing |
| Ctrl+Shift+Space, or Alt+` | Opens and closes the island. Off at first: **Settings, Behaviour**, "Open island key" |
| Alt+1, Alt+2… | Opens the first tabs, and closes the island again. Off at first: **Settings, Behaviour**, "Tab keys" says how many tabs get one, up to 9 |
| Ctrl+Alt+T, or Ctrl+Alt+Space | Starts the timer with the minutes you used last (25 at first), pauses it, and goes on. Off at first: **Settings, Tabs**, "Timer key" |
| Space on a file in Explorer | Preview |
| Win+1 to Win+9 | The dock's apps, while the dock is on |
| Windows key, Win+S | The dock's own Start and Search, once you choose them. The Copilot key opens Search too, if Windows' settings have it open Search |
| Alt+Tab | PixelPerch's own, once you choose it: arrows move, Delete or the × closes a window, Esc leaves everything as it was |

Search and screenshots can have other keys, or none, in Settings. Alt+Space
normally opens a window's menu; that comes back when you pick another key.
With the dock on, **Settings, Tabs, Search key opens** lets the search key open
the dock's own Search instead of the island's.

### Reminders

Type what and when into the box in the Calendar tab, and press Enter. While you
type, the line above says what was understood.

| You write | You are told |
|---|---|
| call mum 6pm | today at 18:00, or on the day you picked in the calendar |
| dentist tomorrow 9:30 | tomorrow at 9:30 |
| report friday 10am | next Friday at 10:00 |
| tea in 5 min | five minutes from now |
| 明天下午3点开会 · 明日15時に会議 · 내일 오후 3시 회의 | tomorrow at 15:00 ("meeting") |
| yarın saat 3'te toplantı | the same, when PixelPerch is in Turkish |

Times can be written in English, Chinese, Japanese and Korean, and in Turkish when
that is PixelPerch's language.

Days with a reminder have a dot. If the island is hidden at that time, for
example behind a game, you hear the sound and see the reminder afterwards. If
the PC was off, you see it at the next start.

### Your calendars

The Calendar tab can show the events of Google Calendar, Outlook or Todoist
too, each calendar with a colour of its own. In **Settings, Calendar**, pick
where your calendar is, follow the three steps to copy its secret link, and
press **Paste link**: PixelPerch checks it at once and says how many events it
found. There is no sign-in, and PixelPerch only reads the calendar, every half
hour. Ten minutes before an event, the island says so; that can be switched
off on the same page.

The tab also says which week the picked day is in, by ISO. If week 1 is the one
with 1 January where you work, as in the US, choose that in **Settings, Calendar,
Week numbers**.

### The file shelf

Hold the files over the pill until it opens, and drop them on "Keep on the
shelf". They stay where they are; the shelf only remembers them. The switch at
the top says what dragging out does:

- **Copy**: like copy and paste. The original stays, and the file stays on the
  shelf for the next place.
- **Move**: like cut and paste. The file goes to the new folder and leaves the
  shelf.

### Convert files

Open the Tools tab and choose files, or drag files onto the island and drop them
on "Convert". The new file goes next
to the original, which is never changed or overwritten.

| From | Into |
| --- | --- |
| Pictures | PNG, JPG, TIFF, BMP, or one PDF of several |
| Sound | MP3, M4A, WAV, FLAC |
| Video | MP4, a smaller MP4, or just the sound |
| PDF | Word, text, a picture of each page |
| Word, RTF, ODT, text | PDF, Word, text, RTF, pictures |
| Excel, ODS, CSV | PDF, Excel, CSV (a file for each sheet) |
| PowerPoint, ODP | PDF, PowerPoint, pictures |

Documents need Microsoft Office or LibreOffice (free) on the PC. Pictures,
sound, video and PDF pages need nothing. Everything happens on your PC. Files
with a password, and videos Windows can't play, can't be converted.

### Quick Controls

A click on a tile switches it. The **›** opens a page inside the island: Wi-Fi
networks, Bluetooth devices, accessibility, projecting and casting. Scroll over
the tiles for the second page, and over volume or brightness to change it. What your PC doesn't have, such as Wi-Fi on a
desktop with a cable, is grey and comes last. On the sound page, each app has a
volume and a mute button of its own.

## The dock

![The dock](docs/pictures/dock.png)

Off at first. Switch it on in **Settings, Taskbar**, and it takes the place of
Windows' taskbar:

- your pinned apps, running apps, and live previews of their windows
- a button for each browser profile
- with several screens: all apps on each dock, or only the ones open there
- tray icons (on the main screen or on every one), battery, microphone, and a
  clock if you want one. A click on the clock opens Windows' notifications and
  calendar, or the island's tab for one of them (**Settings, Taskbar, Clock opens**)
- the Wi-Fi networks around, to switch between, on a click on the network icon
- unread notifications counted on the apps
- the Recycle Bin, if you want it: click to open, drop files on it to delete them
- at the bottom, top, left or right, on one screen or all
- its icons in the middle, or from the left as in older Windows (**Icon alignment**)
- hanging from the edge like the island, or floating
- hidden while a window is maximised, always, or never; an app that flashes for
  attention brings it out for a few seconds, or it stays out until you have seen
  an app's notification (**Stay visible on notifications**)

In **Settings, Taskbar**, **Icons by the clock** lists every app's tray icon.
Ticked ones stay on the dock, and the others go under **^**. Turn on
**Always show all tray icons** to keep every icon on the dock.

With **Tray icons** set to **Main screen**, only the date and time follow
the apps on other docks. Choose **Every screen** for all system controls.

### Its own Start, Search and Alt+Tab

All three are off at first, and Windows' own stay until you choose these.

| | |
|---|---|
| **Start** (Settings, Taskbar, **Start opens**): your desktop's picture with the time, the song that plays, pinned apps on tiles in their own colours, what you installed lately, all apps by letter (Chinese names by pinyin), and what you opened last. Typing searches.<br>![Start](docs/pictures/start.png) | **Power and account**: the round buttons grow into Lock, Sleep, Hibernate, Shut down and Restart, and into your account with **Sign out**. The Windows key opens this Start too.<br>![The power buttons in Start](docs/pictures/start-power.png) |
| **Search** (Settings, Taskbar, **Search opens**): a bar in the middle of the screen that grows with what it finds, for apps, files and settings. It keeps its own history (the last 10 things, with **Clear** and an × on each), and Win+S opens it too.<br>![Search on the dock](docs/pictures/dock-search.png) | **Alt+Tab** (Settings, General, **Alt+Tab shows**): your windows glide past as live pictures, the chosen one large in the middle.<br>![Alt+Tab](docs/pictures/alt-tab.png) |

**Folders in Start**: drag a pinned app onto the middle of another and wait a
moment until it lights up, then let go. A click opens the folder; drag apps in
it to reorder them, or out of it. Click its name to change it, and right-click
the folder to take it apart (**Ungroup**).

Right-click PixelPerch's tray icon to switch between the Windows taskbar
and PixelPerch's dock.

Drag apps to reorder them. Drop a file on an app to open it there. The dock also
stays in view with Win+Tab, and a click on it works there.
Right-click the Start button for what Windows has under Win+X, above the button
and in the dock's own glass, and an app for its Jump List (recent items and tasks), plus **End task** when it is on in Windows' settings. To get
Windows' own taskbar back, right-click the dock or PixelPerch's tray icon.
Right-clicking the dock also gives Windows' Task Manager, Settings, Pause
notch, Restart and Quit,
so the tray icon can be switched off in **Settings, General** while the dock
is on; with the dock off the icon stays, since it is then the way to Settings
and Quit. If PixelPerch
ever stops unexpectedly, Windows' taskbar comes back by itself.

## File preview

Select a file in Explorer or on the desktop and press **Space**. The arrow keys
go on to the next file; Space or Esc closes it. Pictures and text always work;
other files, such as PDF and Office ones, work when Windows has a preview for
them. A folder lists what it holds, with the icons Explorer shows: click an item
to look at it, double-click to open it.

## Updates

A new version comes about once a week, when there is something to fix or add.
It is the same for both; the Store's can be a few days later, because
Microsoft checks each one first.

**From the Microsoft Store:** the Store updates it.

**With the setup file:** PixelPerch looks for a new version here on GitHub
every hour. When there is one, an **Update** button shows in the island.
One click puts it in place, and your settings stay. Nothing is installed without that click, and only
updates signed with this project's own key are accepted.

To look right now: **Settings, Data & about**. To switch it off: **Settings,
General**.

## Uninstall

**Windows Settings, Apps, Installed apps, PixelPerch, Uninstall.** You can keep
your settings and history, or delete them too. The copy from the Store always
takes them with it, screenshots too, so copy the ones you want to keep first.

## What goes online

Only this. There is no account and no tracking, and nothing about you or your
files is sent.

| Service | When | What it gets |
|---|---|---|
| GitHub | only with the setup file's copy: every hour, with "Look for updates" on | a request for the newest version |
| Open-Meteo | in the Widgets tab, once you typed a place | that place |
| Wallhaven, Picsum, Bing | in the Wallpapers tab, and once a day with "Daily" on | the section you look at |
| LRCLIB | while music plays, with "Synced lyrics" on (off at first) | the song's title and artist |
| Your calendar's service (Google Calendar, Outlook, Todoist) | every half hour, once you pasted its link in Settings, Calendar | a request for that calendar, by its link |
| Google | only when you pick "Search the web for …" | the words you typed |

As with any website, these services see your internet address. The whole
[privacy page](PRIVACY.md) is short, too.

## Your data

A backup: **Settings, Data & about, Export** puts your settings, notes, tasks and
reminders into one file, and **Restore** brings them back, on another PC too.
PixelPerch then starts again. What you had before stays in `data\before-restore`.
Clipboard history, screen time and calendar links aren't in the file. If you keep
screen time for longer now than the backup says, that stays. Keep the file safe:
anyone who has it can read the notes in it.

Everything is in the `data` folder next to `pixelperch.exe`. Unless you chose
another folder, that is `%LOCALAPPDATA%\Programs\PixelPerch\data`. The copy from
the Store has a folder of its own, which **Settings, Data & about** opens.

| What | Where |
|---|---|
| Settings | `config.toml` |
| Clipboard history (at most 200 items; pictures at most 200 MB) | `clipboard\` |
| Screenshots, until you delete them | `screenshots\` |
| Wallpapers you picked, and a copy of your own one | `wallpapers\` |
| The last things opened from Search | `search.json`, and `dock-search.json` for the dock's own Start and Search |
| Which pinned apps are together in a folder of the dock's own Start | `start-folders.json` |
| Notes | `notes.json` |
| Reminders, until a week after their time | `reminders.json` |
| The links of the calendars you follow, always encrypted (their events are not kept) | `calendars.json` |
| Where the files on the shelf are, not the files themselves | `shelf.json` |
| How long each app was in front and in the background, for two weeks unless you choose longer (up to 2 years) | `screentime.json`, and `screentime-older.json` for all but the last two weeks |
| On how many days you opened the island, to ask you once for a star on GitHub (the copy from the Store: for a rating there) | `rating.json` |

Copies from password managers are encrypted, so only your Windows account can
read them. You can also leave them out, in Settings. The copy from the Store
leaves them out at first, and encrypts everything in this table except settings
and pictures.

**Screen time** never leaves your PC. It counts only names of apps and minutes,
not what you do in them. "Background" is how long an app ran behind another one,
also in the tray, while you were at the PC; it counts for apps you have opened in
the last two weeks, and isn't part of the total. "12% less" compares the time per
day with that of the week, month or year before, once that one was counted from its
start. One that isn't over is compared without today, with as many days of the one
before. Days without use count there, but not in the average beside it. Screen time
is kept for 2 weeks; if you want to look further back, choose 3 months, 1 year or 2
years in **Settings, Tabs**. To stop it, switch the tab off there. What was counted
then stays until you delete it: the bin in the tab does that, so use it first.

## Questions

**I see every notification twice.** Windows still shows its own banner. Turn
off "Show notification banners" in Windows Settings, System, Notifications.

**A song doesn't show up.** The app that plays it must appear in Windows' own
media controls. Browsers, Spotify and most players do.

**"Set up" in the Notifications tab does nothing.** That was a fault of the
portable copy up to 1.3.0. Update, then click **Set up** once more.

**Does it work on Windows 10 or ARM?** Yes, since 1.4.0: see [Install](#install).

**Something is wrong.**
[Open an issue](https://github.com/Rover1218/PixelPerch/issues) and say what
you did, what happened, and your Windows version.

## Build it yourself

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools.

```powershell
git clone https://github.com/Rover1218/PixelPerch
cd PixelPerch
cargo test
cargo build --release
```

`target\release\pixelperch.exe` is the app. Renamed to `PixelPerch-Setup.exe`
it is the setup. How the code is put together and how releases are made is in
[CLAUDE.md](CLAUDE.md), for people as well as for coding agents.

## Contributing

Want to help? Thank you! Come and talk to us on [Discord](https://discord.gg/HwNubv9J5U), about PixelPerch and
new projects too. No plugins, and please ask before you build a new tab: we'll
usually say no. Here is how it works:

1. Pick an [open issue](https://github.com/Rover1218/PixelPerch/issues), or
   open one first if yours isn't there.
2. Open a pull request that names it (`Fixes #123`).
   [CodeRabbit](https://www.coderabbit.ai), an AI reviewer that is free for open
   source, comments on it first. It can be wrong, so say so if you disagree.
   Then a person checks it, tests it and merges it if all is well.
3. **Keep it small: one fix or one feature per pull request**, not 10 or 15
   issues together. Small ones are checked and merged much sooner.
4. Fill in the pull request template and follow
   [CONTRIBUTING.md](CONTRIBUTING.md).

## Sponsors

PixelPerch is free here and stays free. If you or your company want to help pay
for the work, you can
[sponsor it on GitHub](https://github.com/sponsors/Rover1218). If you
want, your name (from $100 a month) or your logo (from $500 a month) goes here
with a link while you sponsor.

Sponsors don't decide what gets built: see [GOVERNANCE.md](GOVERNANCE.md).

## Licence

[MIT](LICENSE). The logos in `res/brands` belong to their owners and are only
used to point to their services; see
[res/brands/LICENSE.txt](res/brands/LICENSE.txt). PixelPerch has nothing to do
with Microsoft, Apple or any of the services it links to.
