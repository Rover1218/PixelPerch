# Changelog

What changed in each version of PixelPerch, newest first: the notes of each release on GitHub. The app shows them in Settings, Data & about, What's new.

# 1.4.3 (2027-01-02)

**PixelPerch 1.4.3 repairs what 1.4.2 broke on some PCs, and brings many wishes from GitHub.** It has folders in its own Start, a search in Settings, and now speaks Persian and Italian too. Thank you to the 19 people who wrote code for it, and to everybody who reported and tested!

## Which file do I need?
| Your PC | Setup (recommended) | Portable, without installing |
|---|---|---|
| **Windows 11 or 10**, Intel or AMD (most PCs) | [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.3/PixelPerch-Setup.exe) | [PixelPerch-portable-x64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.3/PixelPerch-portable-x64.zip) |
| **Windows on ARM** (Snapdragon) | [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.3/PixelPerch-Setup-arm64.exe) | [PixelPerch-portable-arm64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.3/PixelPerch-portable-arm64.zip) |

- **Not sure?** Take `PixelPerch-Setup.exe`. Your processor is named in Windows Settings, System, About.
- **Already have PixelPerch?** You don't need to download anything: click **Update** when it shows in the island.
- **Windows 10** needs version 2004 or later.
- **Portable:** unzip it anywhere and open `pixelperch.exe`.
- `update.json` and `update-arm64.json` are for PixelPerch's own updates, and "Source code" is for developers. You don't need them.

## New
- **Folders in the dock's own Start**: drag a pinned app onto the middle of another, wait until it lights up, and let go (#447, #544, #548)
- **A search in Settings**, also with Ctrl+F: type a word, and it finds the setting on any page (#500)
- **Persian and Italian**: PixelPerch speaks 16 languages now. Thanks @AsterLywin (#440, #441) and @albertogiacomel (#509, #510)
- **Liquid Glass**, a new theme: clearer glass with a line of light around its edge. **Settings, Appearance**
- **The dock stays in view with Win+Tab**, and a click on it works there (#542)
- **A right-click on Start** opens what Windows has under Win+X, above the button and in the dock's own glass (#463)
- **Wi-Fi networks on the dock**: click the network icon to see them and switch. Thanks @ufuksagcan (#554)
- **All icons by the clock on the dock**, none under **^**: **Settings, Taskbar, Always show all tray icons**. Thanks @Omer-Gever (#540, #579)
- **The dock's icons can start at the left**: **Settings, Taskbar, Icon alignment**. Thanks @Lorakahn (#485, #560)
- **A full-size look at a window** when you point at its small picture on the dock: **Settings, Taskbar, Live window preview**. Thanks @fffffq00 (#426)
- **Show in folder** for an app in Start and on the dock: hold Shift and right-click. Thanks @casual1st (#470, #556, #557)
- **The dock's clock** can open the island's Notifications or Calendar: **Settings, Taskbar, Clock opens** (#523)
- **The search key** can open the dock's own Search: **Settings, Tabs, Search key opens**. Thanks @Sarusbr (#525, #545)
- **The Copilot key** opens PixelPerch's Search, if Windows' settings have that key open Search. Thanks @Omer-Gever (#574, #578)
- **The battery beside the time** on the island, for laptops: **Settings, General, Battery on the island** (#546)
- **A short popup for a new song**, with its title, artist and cover: **Settings, Popups, New song** (#552)
- **A right-click on the island** switches between the thin line and the pill over maximised windows (#580)
- **The closed island can keep a paused song** for 10 minutes: **Settings, Music, Keep a paused song** (#550)
- **Your own music players** as buttons in the Music tab: **Settings, Music, Your own players** (#481)
- **Lyrics for more songs**, and **Lyrics timing** in Settings, Music, when they come too early or too late. Thanks @alanchan-io (#446, #536)
- **The timer**: type your own minutes, which stay in a list, and give it a key. Thanks @DPhngNam (#401, #522) and @kisrocker (#558, #569) (#549)
- **Tabs in more ways**: Alt+1, Alt+2… open the first ones, they can open when the pointer rests on them (#439), and the wheel goes on from the last to the first. Thanks @TuranAktass (#430) and @Fearfull12 (#508, #528)
- **The wheel over volume and brightness** in Quick Controls changes them. Thanks @enigmacpp (#449)
- **Windows' camera and microphone effects** in Quick Controls, on Copilot+ PCs. Thanks @cehojac (#297)
- **A × on each card** of PixelPerch's own Alt+Tab closes that window
- **`*.pdf`, `report*` and `*invoice*`** find files in Search (#477)
- **Week numbers** can begin with the week of 1 January: **Settings, Calendar** (#451)
- **Chinese app names in Start** stand under A to Z by pinyin, when Windows or PixelPerch is in Simplified Chinese (#581)
- **A folder's look with Space** lists its files with their own icons (#539)

Most of these are off at first, so nothing changes unless you want it to.

## Fixes
- **Wrong, flickering or missing pictures** on the island and the dock on some PCs, above all with AMD chips. PixelPerch now draws with the graphics chip your screen is connected to, and waits for its driver when Windows starts (#462, #469, #506, #517, #519, #575)
- **Windows 10: apps come back from the dock without a delay**, also from the previews and from Search. Thanks @Omer-Gever (#473, #576)
- **Windows 10: icons by the clock that were missing** are there (#529, #540)
- **Notifications show over games and fullscreen apps** when **Hide in fullscreen** is off (#553). Those of apps such as QQ show again (#521), and alarms say their real text (#471)
- **Start opens where Windows' "Taskbar alignment" says**: in the middle, or at the left. Thanks @casual1st (#457, #458). Beside a dock on the left or right it stands next to the icons. Thanks @orventh (#573)
- **A hidden dock comes out with PixelPerch's own Start.** Thanks @yosoymitxel (#465, #514, #555)
- **Start needs only one click** when the desktop is in front. Thanks @casual1st (#454, #455)
- **PixelPerch's Start and Search open over apps run as administrator** too (#565), and come at once over a fullscreen game
- **"Keep room for the island"** works with the dock on, and after Windows Explorer restarts (#566)
- **Icons by the clock**: a right-click opens the app's own menu. Thanks @Lorakahn (#492, #559). Grey or old pictures are gone. Thanks @Aanand010907 (#531, #532). Nothing is left running twice when Windows Explorer restarts. Thanks @Omer-Gever (#582)
- **Apps in Start** have clean names, without ".exe", and **Run as administrator** is there for apps from the Store that can do it. Thanks @casual1st (#460, #461, #474, #475)
- **The weather finds places in your own language.** Thanks @alanchan-io (#533). Taiwan's cities are found by their Chinese names (#498)
- **Keyboards that share a language** can be told apart on the dock. Thanks @enigmacpp (#448)
- **Events that go past midnight** show in the calendar. Thanks @amShivRai (#534, #551)
- **Nearby sharing** shows its real state. Thanks @Fearfull12 (#480, #527)
- **The dock**: Discord's new version is one icon again (#484), windows on other virtual desktops follow Windows' setting (#497), the network icon says when there is no internet (#486), and the clock stays readable beside large icons (#459)
- **The volume popup** also shows when you press the key at 100% or at 0% (#552), and brightness no longer covers the screen's name in Quick Controls (#483)
- **With PixelPerch's own Alt+Tab**, a window that was minimised no longer flies in from the left
- **Small and light, still.** The app is 3.1 MB. With the island, the dock, Start, Search and Alt+Tab all on, Task Manager shows about 50 MB of memory after the start, and next to no processor time while you don't use it.

# 1.4.2 (2026-12-28)

**PixelPerch now has its own Start, Search and Alt+Tab.** All three are off at first: switch on what you like, and Windows' own come back with the same switch.

## Which file do I need?
| Your PC | Setup (recommended) | Portable, without installing |
|---|---|---|
| **Windows 11 or 10**, Intel or AMD (most PCs) | [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.2/PixelPerch-Setup.exe) | [PixelPerch-portable-x64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.2/PixelPerch-portable-x64.zip) |
| **Windows on ARM** (Snapdragon) | [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.2/PixelPerch-Setup-arm64.exe) | [PixelPerch-portable-arm64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.2/PixelPerch-portable-arm64.zip) |

- **Not sure?** Take `PixelPerch-Setup.exe`. Your processor is named in Windows Settings, System, About.
- **Already have PixelPerch?** You don't need to download anything: click **Update** when it shows in the island.
- **Windows 10** needs version 2004 or later.
- **Portable:** unzip it anywhere and open `pixelperch.exe`.
- `update.json` and `update-arm64.json` are for PixelPerch's own updates, and "Source code" is for developers. You don't need them.

## New
- **The dock's own Start**, for those who want one: your desktop's picture with the time, the song that plays, pinned apps on tiles in their own colours, what you installed lately, all apps by letter, your account, and Lock, Sleep, Hibernate, Shut down and Restart. It is off at first: **Settings, Taskbar, Start opens** (#336)
- **The dock's own Search**: a bar in the middle of the screen that grows with what it finds, and keeps its own history. Also off at first: **Settings, Taskbar, Search opens** (#375)
- **Its own Alt+Tab**: live windows glide past, the chosen one large in the middle. **Settings, General, Alt+Tab shows**
- **The lyrics come first** on the closed island: the line being sung is the large one, the song's title is small below it. They can also stay over maximised windows: **Settings, Music, Pin lyrics over maximised windows**. Thanks @Omer-Gever (#427, #432, #433)
- **A hidden dock can stay out while an app has a notification**: **Settings, Taskbar, Stay visible on notifications**. Thanks @Omer-Gever (#424, #434)
- **A switch for the battery** on the dock. Thanks @TheKyuke (#392, #435)
- **PixelPerch is on Discord**: a button in Settings, Data & about
- **Reminders and tasks in Chinese, Japanese and Korean**: write the time in your own words, such as `明天下午3点开会`, `明日15時に会議` or `내일 오후 3시 회의`. Thanks @iajiao (#417)
- **Reminders and tasks in Turkish**, when PixelPerch is in Turkish: `yarın saat 3'te toplantı`, `cuma kirayı öde`, `yarım saat sonra ara`. Thanks to Ebrar Bigeç, who asked for it with a [video about PixelPerch in Turkish](https://www.youtube.com/watch?v=YzYTLvBZ9Z8)
- **Compact status icons**: turn it on in Settings, Taskbar, and the icons beside the clock stand closer together, at the same size. Thanks @lijoantony7 (#412, #421)

## Fixes
- **Settings and screen time survive a locked file**: when a virus scanner or a sync program held one for a moment, the settings could fall back to their defaults, and days of screen time could go. Thanks @Omer-Gever (#418)
- **Typing Chinese, Japanese and Korean in the island**: the list of words opens beside the text, not at the bottom of the screen. Thanks @iajiao (#417)
- **A wider or taller closed island** is that size with only the clock in it too. Thanks @shehab1545 (#436)
- **An app opened from its tray icon over a fullscreen app** comes to the front, and **Close window** isn't offered for an app run as administrator, which wouldn't listen. Thanks @Siha0569 (#304, #281)
- **The volume slider of players that play through a helper program**, such as Spotifast, works again. Thanks @Lock8d (#236)
- **The dock keeps its height** while its icons grow under the pointer. Thanks @MiniFullC (#428)
- **Win+1 to Win+9** work while you type in the island. Thanks @TuranAktass (#429)
- **Start, Search and Quick Settings open over a windowed game** that keeps the keyboard. Thanks @Omer-Gever (#423, #431)
- **Small and light with all of it on.** The app is 3.0 MB, a little less than 1.4.1. With the island, the dock, Start, Search and Alt+Tab all on, Task Manager shows about 50 to 70 MB of memory.
- **Text in the island and in Search stays sharp while it scrolls.**

# 1.4.1 (2026-12-27)

**PixelPerch 1.4.1 fixes two security problems that were reported privately, so everyone should update.** It also fixes more than 30 bugs, and brings the Recycle Bin on the dock, your choice of which icons by the clock stay there, and cut, copy and paste in every box.

## Which file do I need?
| Your PC | Setup (recommended) | Portable, without installing |
|---|---|---|
| **Windows 11 or 10**, Intel or AMD (most PCs) | [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.1/PixelPerch-Setup.exe) | [PixelPerch-portable-x64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.1/PixelPerch-portable-x64.zip) |
| **Windows on ARM** (Snapdragon) | [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.1/PixelPerch-Setup-arm64.exe) | [PixelPerch-portable-arm64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.1/PixelPerch-portable-arm64.zip) |

- **Not sure?** Take `PixelPerch-Setup.exe`. Your processor is named in Windows Settings, System, About.
- **Already have PixelPerch?** You don't need to download anything: click **Update** when it shows in the island.
- **Windows 10** needs version 2004 or later.
- **Portable:** unzip it anywhere and open `pixelperch.exe`.
- `update.json` and `update-arm64.json` are for PixelPerch's own updates, and "Source code" is for developers. You don't need them.

## New
- **What's new** in Settings, Data & about: every version's notes, as on this page, right in the app. Pick a version to read what it brought.
- **Traditional Chinese** (繁體中文), picked by itself on Windows set to Taiwan, Hong Kong or Macau Chinese. Thanks @s1ttidoe477 (#320)
- **Hebrew reads right to left everywhere**: the island, its popups, the dock's menus, Settings and the setup are mirrored. And **Settings follows a light theme** with a light window. Thanks @Y-PLONI (#318)
- **Go to the player from the Music tab**: click its name (Spotify, Brave...) under the song, and its window comes to the front. Thanks @bruuhim (#343)
- **Light under the pointer** in Settings, Taskbar: turn it off to hide the light square behind the dock icon you point at. Thanks @KerimSaman (#322)
- **The Recycle Bin on the dock**, if you want it: turn it on in Settings, Taskbar. Click it to open the bin, drop files on it to delete them, and right-click it to empty it; Windows asks first, as always. Thanks @Oztugr (#364)
- **Do Not Disturb**: while it is on in Windows, new notifications no longer pop up on the island; they wait in the Notifications tab. A button in that tab turns it on and off. Thanks @Omer-Gever (#352)
- **Cut, copy and paste** in Todo, reminders and the search boxes (Ctrl+X, C and V), and with a right-click there and in Notes. Thanks @Tamilvendhan23 (#393)
- **Choose which icons by the clock stay on the dock**: Settings, Taskbar, "Icons by the clock". Ticked ones stay, the others go under `^`. It works on Windows 10 too, which has no such setting of its own for the dock. Thanks @aktastarik (#399)
- **An app's right-click menu on the dock shows everything you pinned**, up to 20 folders or files, not only five. Thanks @sgkpnr1126 (#411)
- **Middle-click closes an app**, if you want it: turn it on in Settings, Taskbar. With several windows open it closes the one in front. Thanks @DarkCent (#403)
- **Screen time by month and year**: a month is a calendar, a year has a bar for each month, and you see how much more or less it was than the one before. It is kept for 2 weeks as until now, or longer if you choose so in Settings, Tabs, "Keep screen time". Thanks @Omer-Gever (#407)
- **The clock beside the song**: with the title or lyrics on the closed island, turn on "Clock while music plays" in Settings, Music, and the time stays at the end. Thanks @JAnoxill (#409)
- **Sums with a decimal comma** in Search: `1,5*2` gives 3. Thanks @MSelcukAkbas (#381)
- **One small question:** after you have used the island on seven days, PixelPerch asks once if you like it, and never again. A click opens its page on GitHub for a star, or in the copy from the Microsoft Store, the rating there.

## Security
- **The dock ignores fake "a window is minimising" messages.** Another program on your PC could send one to make the dock crash or change its memory. Thanks @SWAN-HTET-NAING for reporting it privately ([GHSA-grp4-h77j-fgxm](https://github.com/Rover1218/PixelPerch/security/advisories/GHSA-grp4-h77j-fgxm))
- **Hardening and privacy** ([GHSA-rfh6-5x47-2vq6](https://github.com/Rover1218/PixelPerch/security/advisories/GHSA-rfh6-5x47-2vq6)). Thanks @Omer-Gever for reporting these privately:
  - A private clipboard item (a password, say) that you copy again from the history stays out of Windows' clipboard history and other clipboard apps.
  - Private items' file names are kept encrypted in the history, like their text, and search doesn't find them.
  - The Settings window is safer while it is closed or moved to another screen.
  - Updates and the uninstaller are kept unchanged in a folder of their own until they start.

## Fixes
- **The dock's status icons follow the icon size**: the tray icons, network, volume, battery and clock grow with the app icons instead of staying small. Thanks @Chenxi174 (#315, #316)
- **App icons on the dock without a coloured square** behind them, for apps such as Notepad, Microsoft To Do and Claude. Thanks @TheKyuke (#345, #356)
- **The dock over a fullscreen game**: its menus and the hidden icons open in front of Start, and the dock stays until you're done with it. Thanks @rambarr01 (#357, #359)
- **Windows 10: a window opened again from the dock** should no longer stay invisible until you use Alt+Tab. Thanks @Thatsomebullshit (#363)
- **Windows 10: tray icons show on the dock** instead of all being hidden under `^`, and you choose which ones in Settings. Thanks @aktastarik (#398)
- **Maximised windows stop above the dock** as soon as you switch Auto-hide off or change the dock's size. Before, the dock covered their bottom edge until PixelPerch started again. Thanks @AbdullahShehzad22 (#410)
- **Fullscreen games come back from the dock the way they do with Alt+Tab.** This should keep the mouse on the game's screen when you have two. Thanks @m4son (#405)
- **With more than one screen**, a window minimises to its button on the dock of its own screen, not always on the first one. Thanks @aktastarik (#400)
- **Switching tabs in the island is smoother**: only the dot under the icons moves, instead of the whole tab being drawn again. Thanks @casual1st (#394)
- **The closed island comes back at once**: the clock and the music bars no longer wait a moment after it closes. Thanks @TheKyuke (#358)
- **Dismissed notifications stay away** instead of coming back for a moment. Thanks @Omer-Gever (#351)
- **Clear all** in Notifications always takes its click, also with the list scrolled. Thanks @casual1st (#361, #362)
- **Night Light** in Quick Controls works when Windows turns it on and off on a schedule. Thanks @Omer-Gever (#350)
- **The dock's Wi-Fi icon shows the right number of bars**; it showed one too few. Thanks @casual1st (#334, #335)
- **The dock's Start button opens other Start menus again**, such as StartOne, as it did before 1.4.0. Thanks @psgonzalogr (#330)
- **Spotifast's volume**: the slider in the Music tab moves the sound you hear. Thanks @Lock8d (#236)
- **A click on a notification** goes to an app that is only by the clock, such as QQ, instead of starting it again. Thanks @Siha0569 (#284)
- **Close window and End task** aren't offered for programs run as administrator: Windows doesn't let PixelPerch close those. Thanks @Siha0569 (#281)
- **Right-click on tray icons**: more apps that were open before the dock show their own menu. Thanks @yqiuwen (#332)
- **Duplicate tray icons** on the dock, left behind when an app such as FortiClient starts its icon again, go away by themselves. Thanks @casual1st (#365, #366)
- **Tray icons that were missing from the dock**, such as Windows Security and WhatsApp from the Microsoft Store, now show. Thanks @casual1st and @nguyendangphiks95-web (#353, #367, #368)
- **Black tray icons on a dark dock**, such as OpenLogi's, turn white so you can see them, and white ones turn dark on a light dock. Thanks @Rivendeller (#389)
- **Bluetooth popups** only come for devices paired with your PC, not for others nearby. Thanks @Rivendeller (#390)
- **The next song starts at 0:00** in the Music tab, also with players such as Spotifast that still send the last song's time. Thanks @efebedelcigil (#373)
- **Brightness of more monitors**: one that answers late, or only to the simpler way of asking, now gets its slider in Quick Controls. Thanks @emirhankaymakc1 (#413)
- **The island comes back on top** when it lost its place over other windows. Thanks @whuBobCat (#416)
- **Typing in Notes** no longer waits for the disk each time the note is saved. Thanks @Nvertd (#395)
- **Signing in on energy saver** waits until the screen has settled, after a laptop with two graphics chips froze. Thanks @Omer-Gever (#319)
- **The Widgets tab's drives** no longer write over each other in Portuguese and other languages with long words. Thanks @thiagodnog (#344)
- **Quick Controls** fits its cards when the island's open height is set low. Thanks @ggbong1300-lgtm
- **The Wi-Fi page says when location is off**, instead of "No networks found", with a button that opens Windows' location settings. Thanks @Tamilvendhan23 and @MSelcukAkbas (#371, #383, #384)
- **The battery of a Bluetooth device** stays visible in Quick Controls when its name is long. Thanks @hieuphampm (#387, #388)
- **Search finds names with the Turkish İ and ı** typed in either case, also in the clipboard and the Task Manager. Thanks @MSelcukAkbas (#377, #379)
- **Settings, AI** says that the AI apps on your PC are all added, instead of that there are none. Thanks @MSelcukAkbas (#376, #380)
- **Wallpapers** can be set on PCs where Windows' usual way fails. Thanks @Convoluted-Dense (#374)
- Two Turkish settings call the dock by its name. Thanks @MSelcukAkbas (#382)
- **Chrome web apps pinned to the dock** no longer show a blank page after a cleaner deletes their icons. Thanks @victorjiax (#313)
- **Screenshots are kept** even when Windows won't let PixelPerch into your Screenshots folder (Controlled folder access, or a OneDrive folder that isn't there). They go to PixelPerch's own folder and still show in the Tools tab. Thanks @Krish5706 (#312)
- More tests for Windows 10. Thanks @zombiek731 (#309, #310, #311)

# 1.4.0 (2026-12-22)

**PixelPerch 1.4.0 is the most stable version so far.** It has more than 40 fixes, big and small, and is more lightweight: it gives memory back soon after the island closes, and does less work in the background.

## Which file do I need?
| Your PC | Setup (recommended) | Portable, without installing |
|---|---|---|
| **Windows 11 or 10**, Intel or AMD (most PCs) | [PixelPerch-Setup.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.0/PixelPerch-Setup.exe) | [PixelPerch-portable-x64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.0/PixelPerch-portable-x64.zip) |
| **Windows on ARM** (Snapdragon) | [PixelPerch-Setup-arm64.exe](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.0/PixelPerch-Setup-arm64.exe) | [PixelPerch-portable-arm64.zip](https://github.com/Rover1218/PixelPerch/releases/download/v1.4.0/PixelPerch-portable-arm64.zip) |

- **Not sure?** Take `PixelPerch-Setup.exe`. Your processor is named in Windows Settings, System, About.
- **Already have PixelPerch?** You don't need to download anything: click **Update** when it shows in the island.
- **Windows 10** needs version 2004 or later.
- **Portable:** unzip it anywhere and open `pixelperch.exe`.
- `update.json` and `update-arm64.json` are for PixelPerch's own updates, and "Source code" is for developers. You don't need them.

## New
**Windows 10 and ARM64**
- **Windows 10**, version 2004 or later, with the same setup file, and in the Microsoft Store. Windows 10 has no blur, so the glass is a see-through tint. This is the first version for it and it needs your help: [tell us what doesn't work](https://github.com/Rover1218/PixelPerch/issues). Thanks @rajaabdurrafay for trying it on a real Windows 10 PC, and @zombiek731 for a version of it (#295)
- **ARM64** (Snapdragon laptops) with a setup of its own: `PixelPerch-Setup-arm64.exe`. A first version too. Thanks for the idea and the groundwork in #289

**Island**
- **Choose what stands beside the time** on the closed island: the weekday, the date, Windows' short date, or only the time (#163)
- **Clock size**: make the closed clock up to 150% bigger, in Settings, Appearance. Thanks @Omer-Gever (#239, #62)
- **Keep the island on your other screen**, not only on the main one (#184)
- **Scrolling glides** in every list. Thanks @tanishrajh (#157)
- **Space on a folder** shows what is in it, and a click goes in. Thanks @toanvc0910 (#178)
- **Click to open** the island instead of pointing at it, and a key that opens it from any app. Thanks @Omer-Gever (#257)
- **Lyrics on the closed island**, line by line. Thanks @Omer-Gever (#256)
- **Switch between players**: when two or more have music or a video, dots in the Music tab show the next one (#261)
- **The clock can stay in fullscreen.** Thanks @MiniFullC (#246)
- **Drag the AI tab's tiles** into your own order. Thanks @MiniFullC (#266)
- **Search brings an open app forward** instead of starting it again. Thanks @MiniFullC (#250). Editors, browsers, File Explorer and Terminal open a new window; open windows are listed below the app, and **+** opens one more

**Search**
- **Paste a path** and Enter opens that file or folder. Thanks @Lawhoer (#283)
- **Windows' own tools**: Device Manager, Disk Management, Environment variables and more, also by names like regedit and services.msc (#288)
- **Ctrl+Backspace** deletes the last word, here and in every other one-line field. Thanks @marc6310 for the idea (#306)

**Dock**
- **A hidden dock slides out** for a few seconds when an app flashes for attention (#293)
- **A button for each browser profile**, even when only the browser is pinned. Thanks @toanvc0910 (#179)
- **Only open apps**: each screen's dock can show just the apps open there (#185)
- **The icons under "^" show their names** when you point at them (#177)
- **A side dock's icons can start at the top.** Thanks @ifroute (#233)
- **Docks without the tray** keep just the clock beside their apps. Thanks @JaxhLee (#213)
- **IME mode**: 中 or 英 on the dock for Chinese keyboards, and the same for Japanese and Korean (#274)
- **Back to the dock** from the tray icon's menu, after switching to Windows' taskbar. Thanks @JaxhLee (#214)
- **Your own order** for the items beside the clock, with `status_order` in the config file. Thanks @Omer-Gever (#254)

**Task Manager**
- **A tile for the NPU** on PCs that have one. Thanks @cehojac (#296)

**Quick Controls**
- **Mute one app** with the button beside its volume. Thanks @Omer-Gever (#241)

**Backup**
- **Export and Restore** in Settings, Data & about: your settings, notes, tasks and reminders in one file, for a new PC or a fresh Windows. Thanks @joseorteha for the idea (#154)

**Languages**
- **Hebrew**, written right to left. Thanks @yosef-chai (#188, #192)

## Fixed
**Dock**
- An app clicked while Start is open over a fullscreen game stays in front of it (#304)
- PixelPerch's own Settings window always has its icon (#261)
- The Show desktop line stands in the middle of its light, and turning it on turns Show desktop on
- No window stays on top of everything after Show desktop or Win+D (#194, #197)
- Windows of programs run as administrator get their button, and open again after being minimised. Thanks @casual1st (#160, #234)
- UAC prompts and other windows that only flash get their button (#205)
- Pinning an app or dragging a pin no longer makes the dock stall (#183)
- A window left off-screen comes back with one click. Thanks @June0821 (#210)
- The close button on window previews works every time. Thanks @JaxhLee (#215)
- A floating dock stays out while the pointer crosses the gap to it. Thanks @JaxhLee (#211)
- Tray icons added while Windows was starting keep up with their apps (#162, #170)
- The tray buttons' backgrounds line up. Thanks @JaxhLee (#217)
- Changing the dock's size, shape or side no longer shows Windows' taskbar for a moment. Thanks @ifroute (#232)
- A click anywhere on the dock closes an open menu (#187)
- Each keyboard language shows once. Thanks @Omer-Gever (#240, #237)
- File Explorer's and Zalo's windows join their pins. Thanks @toanvc0910 for Zalo (#171, #176)
- Start opens over fullscreen apps and windows run as administrator. Thanks @casual1st (#235, #209)
- A click on PixelPerch's own dock icon opens Settings. Thanks @Fearfull12 (#231, #223)
- Windows' Search is no longer cut off beside a dock on the side (#277)

**Island**
- **The portable copy can show notifications**: "Set up" in the Notifications tab did nothing there (#253). Update, then click it once more
- Spotify from its website, and other players that are only in the Start menu, get their button in the empty Music tab (#261)
- PixelPerch starts again by itself when the graphics driver restarts (#189)
- Muting the microphone also mutes the one used for calls. Thanks @pasqualezicchillodev (#202)
- The volume slider works with players whose sound comes from a helper program, such as Spotifast (#236)
- The time bar can be dragged only when the player allows it (#244), and players that don't report a song's length say so. Thanks @MiniFullC (#247)
- No volume popup while a voice-typing tool lowers the sound by itself. Thanks @MiniFullC (#248)
- The sound output and app volume lists scroll. Thanks @aloneangel45 (#181)
- The brightness percentage shows with several screens too (#191)
- Brightness of a second monitor no longer says "Not adjustable" (#273)
- Marking an area for a screenshot is smooth on large screens (#263)
- Long event titles are no longer cut. Thanks @joseorteha (#158)
- The mouse wheel works over the Music tab's volume. Thanks @Omer-Gever (#255)
- Clicks beside a popup reach the window behind it (#275)
- The lights on the music and shelf buttons have the right shape. Thanks @Lawhoer (#268, #270, #272)
- Notification popups show the message too, and a click goes to the app's open window (#284)
- The island's date is in the right order in Chinese, Japanese and Korean
- Settings says so when a change can't be saved (#279)
- A minimised window comes back when you click its preview. Thanks @Kozkan03 (#285)
- Calendars that couldn't be read are tried again after a minute, not half an hour (#294)
- The weather asks which place you mean when several have the same name (#294)
- The island opens again after a fullscreen app, and when the pointer comes straight back. Thanks @aloneangel45 (#182)

## Also
- A YouTube button in Settings, Data & about

## Smaller and lighter
The app is now about 2.7 MB, gives memory back soon after the island closes, and checks the tray icons with much less work.

# 1.3.0 (2026-12-16)

## New
- **Opacity slider** for the island and the dock, in Settings, Appearance (#150)
- **Windows accent colour** as an option for the island. Thanks @tanishrajh (#147, #139)
- **The closed island can hide completely** until you point at it, good for OLED screens (#136)
- **Smooth scrolling and a thin scrollbar** in the island's lists. Thanks @tanishrajh (#145)
- **The open island lights up** what the pointer is over. Thanks @tanishrajh (#135)
- **Drives are cards you can click** to open them in File Explorer (#148)
- **Jump lists in the dock's right-click menu**: recent files and an app's own tasks. Thanks @casual1st (#121)
- **Space previews more files**: any type Windows has a preview for. Thanks @toanvc0910 (#120)
- **Tray icons on every screen**, as an option. Thanks @Fearfull12 (#140)
- **Pinned browser profiles** keep their own windows on the dock (#128)

## Fixed
**Dock**
- A crash when the dock goes from edge to edge (#108)
- The hidden icons stay open while you use an icon's menu (#142)
- Steam's window joins its pin (#143)
- Window previews open all at once, and their highlight keeps up (#127)
- A maximised window left off-screen comes back (#131)
- The Search button closes Search again (#132)
- The Show desktop strip is wider and reaches the dock's end (#108)

**Island**
- With two screens, the island follows the pointer to the other one while a fullscreen app hides it. Thanks @Yetkin07 (#149)
- Screens that can't do brightness control no longer go black at every start. Thanks @Yetkin07 (#144)
- Long event titles in the calendar show in full, up to about four lines (#146)
- Files found in Search open on Windows in any language. Thanks @zoxx19 (#122)
- A preview that gets stuck no longer stays on screen (#117)

**Settings**
- Long words on switches are no longer cut. Thanks @joseorteha (#151)

## Smaller
The app is now about 2.9 MB, down from 5.2 MB in 1.2.10.

# 1.2.10 (2026-12-15)

## New
- **Notification count on the island**: click it to open your notifications, swipe one away to dismiss it (#73)
- **Wi-Fi and Bluetooth popups** when a connection comes or goes. Off at first; turn them on in Settings, Popups (#74)
- **The time beside the music** on the closed island, as an option (#57)
- **Task Manager** in the dock's right-click menu (#60)
- **The selected tab's marker slides** between the island's tabs. Thanks @LegendKaymak (#61)
- **Windows settings found by everyday words** in your own language from Search. Thanks @LegendKaymak (#100)

## Fixed
**Dock**
- The keyboard language shows at once after Win+Space, and languages with the same name can be told apart (#60)
- The sound button's tip shows the new volume straight away (#60)
- A minimised game comes back when you click it (#60)
- Apps that set their own icon show it on the dock (#63)
- Icons keep the same picture when they grow under the pointer. Thanks @toanvc0910 (#115)
- A menu's row lights up under the pointer at once. Thanks @toanvc0910 (#114)
- Opening one app no longer clears another app's unread badge. Thanks @LegendKaymak (#103)
- The Wi-Fi button no longer flickers with the network speed on. Thanks @bekirakcagoz (#68)
- A window snapped to half the screen counts as maximised (#56)
- Windows' own microphone icon leaves the dock when the dock's is switched off (#60)

**Island**
- Vietnamese, Chinese and Japanese keyboards type straight into Search and the other fields. Thanks @toanvc0910 (#113)
- Opening Quick Controls no longer makes some external monitors go black. Thanks @Fearfull12 (#107)
- The volume slider at 0% is really silent (#83)
- The Music tab's volume changes the player, not the whole system. Thanks @kanalia7355 (#72)
- Steadier song position and choice of player, and lyrics that keep time. Thanks @LegendKaymak (#82, #97, #104)
- Apple Music's artist and album are shown apart
- Better layout for Widgets and Quick Controls on every island height (#55, #57)
- The island opens in front of a taskbar at the top of the screen
- Popups show in the right place when the island shrinks. Thanks @bekirakcagoz (#69)

**The rest**
- Sums in Search: exact big numbers, no wrong answers from dividing by zero, and sums like 100/10/2 aren't taken for dates. Thanks @LegendKaymak (#59, #81, #98)
- Task Manager's GPU figure is worked out like Windows' own. Thanks @LegendKaymak (#102)
- Safer saving of settings, and Undo in notes keeps your text. Thanks @LegendKaymak (#95, #96)
- Clearer wording in many languages. Thanks @LegendKaymak (#78, #79, #80, #91, #92, #93, #94)

# 1.2.9 (2026-12-13)

## New
- **A new Settings window in the Windows 11 style** (#48): Windows' own Mica background, a plain sidebar, a card for each setting, and switches with On/Off beside them.
- **Todo tab**: write "Pay rent friday" and the task gets that day; overdue tasks turn red, done ones fold away. Thanks @zoxx19 (#51)
- **Sums in Search**: type `12*7+3` and the answer shows first; Enter copies it. Thanks @zoxx19 (#50)
- **Sound button on the dock** next to Wi-Fi: shows the level, a click opens the volume, the wheel turns it (#37)
- **Network speed on the dock**: an option to always show it, with or without the network icon (#37)
- **Flat full-width dock** with square corners, like Windows' taskbar (#37)
- **Option to hide the Start button** on the dock (#40)
- **Song title and artist on the closed island**, as an option (#47)
- **Brightness per screen**, with a chip to switch screens (#36)
- **Bluetooth**: the tile names the connected device, and the list shows its battery when Windows knows it (#36)
- Launch the followed player from the Music tab (#44), and your own assistants get a colour of their own (#45). Thanks @SonAndE14

## Fixed
- Open apps keep their place on the dock instead of changing order by themselves
- Chrome and Edge web apps get their own dock button and icon, and open as themselves (#54)
- With auto-hide on, the dock stays up while a tray icon's menu is open (#53)
- Unpinning an app from the dock or from Windows' taskbar now updates both (#38)
- Picking a keyboard language from the dock's menu switches it, and the dock follows Win+Space straight away (#37)
- The dock stays out of the way of a fullscreen game (#37)
- Apps whose program has no icon show their window's icon (#49)
- Tray icons that Explorer removes (such as Bluetooth's) leave the dock too
- The closed island's clock is never cut off in long languages (#47)
- Ctrl+A selects what is typed, and typing a search no longer speeds up the Task Manager graphs (#39)
- Control Centre's brightness card has room for its slider (#36)
- The dock shrinks back however the pointer leaves, and its highlight stays on the right icon (#37)

# 1.2.8 (2026-12-12)

New:

- **Full-width dock**: always, or only while a window is maximised (Settings, Taskbar).
- **Network and quick settings buttons on the dock**, and a **keyboard language** button that lists your languages to pick from (#21, #33).
- **Search on the dock** opens Windows' search straight away, lifted so it doesn't cover the dock.
- **Drag tray icons** on the dock, and in the ^ flyout, into the order you like (#34).
- **Start and Search bring the dock out**, even over a game (#35).
- **Volume per app** in the island's controls tab.
- **Keep room at the top for the island**, so windows don't go under it (#28).
- **Notifications show the app's own icon**, and a new option, **Pop up when Windows' banners are off**, shows them only on the island (#24).
- **The AI tab is yours to set up**: hide the assistants you don't use, add AI apps found on your PC, or paste any site or program (Settings, AI) (#27).
- **Pick the music player to follow** when several are playing (Settings, Music) (#27).
- **Find any running app** in the Task Manager panel by typing, and scroll the list with the wheel (#22).
- **The clipboard can skip an app's copies** (the ⊘ on a card), and no longer keeps the same picture twice (#22).
- **Right-click the island** for PixelPerch's menu, and the tray icon can be hidden (#20, #22; thanks, InduwaraSMPN).
- **Vietnamese** (thanks, nguyendangphiks95-web) and **Turkish** (#22, #32).
- **A portable zip** with each release, for running without installing (#31).
- **A "Mono" grey theme** and a Windows-blue Start option.
- **Support PixelPerch**: if you'd like to buy me a coffee, there's a link at the bottom of Settings. ❤️

Fixes:

- **The island hides for full-screen video** every time (#17; thanks, abrihamdemisse).
- **Clicks on the dock's apps work while Start or Search is open**, and the app comes to the front (#26).
- **Apps pinned from Start or Windows' taskbar** show up on the dock (#30).
- **Discord and other self-updating apps** stay as one button, and their pin keeps working.
- **No taskbar blink** at Windows startup with the dock on.
- **The island sits below a bar along the top of the screen**, and follows the dock when it moves to or from the top (#18).
- **The thin line keeps its own colour** unless the island takes the music's colour (#7).
- **The tray icon's menu follows PixelPerch's dark or light theme**, and tabs have the same margin below as at the sides (#22).

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. Prefer no install? Get `PixelPerch-portable-x64.zip`. **Already have it?** Click **Update** in the island. From the Microsoft Store, the update comes through the Store.

# 1.2.7 (2026-12-11)

New:

- **PixelPerch in your language:** Portuguese (Brazil), Spanish, French, German, Chinese (Simplified), Japanese, Korean, Hindi and Russian (Settings, General, Language).
- **Touch:** swipe the open island to change tabs or close it, and drag lists and Settings to scroll.
- **A new look for Settings**, with grouped cards and clearer switches.
- **The battery on the dock** opens the island's controls or Windows' quick settings, your choice (Settings, Taskbar). Windows' panel closes on a click anywhere, or on the battery again.
- **End task** in a dock app's right-click menu, when Windows' own End task setting is on (Settings, System, Advanced).
- **Right-click the dock's Start** for Windows' Win+X menu.
- **Click a notification** to open its app. Apps you mute in Windows' notification settings stay muted in PixelPerch.
- New options: **Windows go under the dock**, **Volume with the wheel** and **Line on Show desktop** (Settings, Taskbar); **Thin line while music plays** (Settings, General); **Solid when closed** (Settings, Appearance).
- **Change tabs with the wheel or touchpad**, one tab per notch.
- **The battery icon turns green while charging** (thanks, movlution).

Fixes:

- **The dock reserves its space the way Windows' taskbar does**, so snapping windows works again, and the screen no longer flickers on Alt+Tab or Win+Shift+S.
- **Full-screen games** no longer show the dock on top, and apps that draw their own title bar no longer make it bounce.
- **The previews stay open** when you move diagonally from an icon to them.
- **Tray icons of apps that were ended** go away by themselves.
- **Maximised windows** keep the dock's space after Windows changes it (#9).

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island. From the Microsoft Store, the update comes through the Store.

# 1.2.6 (2026-12-10)

New:

- **Your calendars on the island.** Follow Google Calendar, Outlook or Todoist by their secret link (Settings, Calendar, Your calendars). Read only; the link stays on your PC.
- **The island in your music's colour** while something plays (Settings, Music). The open island keeps its own colours, so text stays easy to read.
- **Larger dock icons**, 100 to 150% (Settings, Taskbar, Icon size).
- **Dock animation speed**: calm, normal or quick, and an optional **Show desktop** strip at the end of the dock.

Fixes:

- **Bluetooth lists your devices.** The page no longer stays on "Looking...": it shows your paired devices at once and which one is connected. When Windows finds nothing, it offers Windows' troubleshooter.
- **Wi-Fi** shows no error while it is off or just turned on.
- **The island opens where it is**, without jumping aside first, and its closing animation no longer looks rushed.
- **The music picture follows the track.**
- **The dock** rests at a roomier size, grows a little under the pointer, and no longer jumps when the pointer leaves or moves between a button and its previews.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island. From the Microsoft Store, the update comes through the Store.

# 1.2.5 (2026-12-09)

Fixes for the dock:

- **The highlight follows the pointer.** It could stay behind on another button, whether you moved slowly or quickly.
- **Windows' own taskbar stays away** while the dock is on. Windows sometimes brought it back, and both were there until the next click.
- **A hidden dock comes out reliably.** Push the pointer against the bottom of the screen, anywhere along it.
- **Labels are centred over their button**, not over the one beside it.
- **The battery** sits in the middle of its highlight.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island. From the Microsoft Store, the update comes through the Store.

# 1.2.4 (2026-12-08)

The same app as 1.1.3 with a new version number. Nothing else has changed.

Coming from 1.1.2 or older? You also get the fixes of [1.1.3](https://github.com/Rover1218/PixelPerch/releases/tag/v1.1.3): the Bluetooth, Wi-Fi and night light switches in Quick Controls, and notifications that are no longer read once their tab is off.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.1.3 (2026-12-08)

- **Bluetooth and Wi-Fi:** the switch on their pages in Quick Controls could jump back, and everything waited while Windows was looking for devices or networks. Both are fixed.
- **Night light:** several fast clicks now end the way the last one left it.
- **Notifications:** they are no longer read once you switch their tab off. Before, that only counted after a restart.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.1.2 (2026-12-07)

- **Icons by the clock:** on some PCs a few of them, such as Steam's or PixelPerch's own, could not be clicked after signing in to Windows. That is fixed.
- **Right click:** some older apps did not open their menu when their icon by the clock was right-clicked. They do now.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.1.1 (2026-12-07)

- **Screen time:** it now also shows how long an app ran in the background, such as Discord behind a game. Only apps you have opened in the last days are counted, and only while you are at the PC. It isn't part of the total.
- **App names:** some apps, such as NVIDIA App, showed extra letters after their name. That is fixed.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.1.0 (2026-12-07)

**Fixed**
- **Dock:** apps that hide in the tray and come back, such as Discord, sometimes stayed missing from the dock. They show again now.

**New**
- **File shelf:** drop files on the island and drag them out again somewhere else. A switch picks **Copy** (the original stays) or **Move** (like cut and paste).
- **Reminders:** type "call mum 6pm" in the Calendar tab and the island tells you at that time. Days with a reminder get a dot.
- **Notes:** a small place to write things down. They save by themselves.
- **Screen time:** how long you used each app today and over the last 7 days. It is on from the start and stays on your PC. To switch it off, open Settings, **Tabs**.
- **Colours:** ready colour sets for the island, or one made from your wallpaper.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.0.2 (2026-12-07)

- **Wallpapers:** "Photos" no longer runs into the "Daily" switch.
- **Task Manager:** a fast disk or network no longer writes over its own label.
- **Settings:** the open island can't be made so narrow that things overlap.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.0.1 (2026-12-07)

- **Quick Controls:** what your PC doesn't have, such as Wi-Fi on a desktop with a cable, now comes last, and its grey tile no longer opens an empty list.

**New here?** Download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. **Already have it?** Click **Update** in the island.

# 1.0.0 (2026-12-07)

The first release.

**PixelPerch** puts a Dynamic Island at the top of your screen: music, search, clipboard history, notifications, quick settings, weather, wallpapers, screenshots, a file converter and more. If you like, it also replaces the taskbar with a glass dock.

**To install:** download `PixelPerch-Setup.exe` below and open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. You need Windows 11.

`update.json` is for PixelPerch's own updater; you don't need it.
