# What to fill in at the Microsoft Store

In Partner Center, on PixelPerch's page, click **Start submission**. The page
names are the ones there. Copy the texts as they are.

## Pricing and availability

Leave everything as it is. **Base price**: 1.99 USD, paid once.

## Properties

- **Category**: Personalization. No subcategory is needed.
- **Second category**: Productivity
- **Personal information**: Yes
- **Privacy policy**: https://github.com/Rover1218/PixelPerch/blob/main/PRIVACY.md
- **Website**: https://github.com/Rover1218/PixelPerch
- **Support contact**: https://github.com/Rover1218/PixelPerch/issues
- **Product declarations**: untick "Windows can include this product's data in
  automatic backups to OneDrive". The clipboard history belongs on the PC only.
  Leave the others as they are.

## Age ratings

It is an app, not a game. Answer truthfully; these are the facts:

- no violence, sex, drugs, gambling or bad language
- no chat or sharing between users, no purchases
- it doesn't find out or share where the user is: the weather is for a place
  they type. Windows only asks about location because it counts the list of
  Wi-Fi networks as that
- it shows pictures from the internet (wallpapers) and opens websites in the
  user's browser, but isn't a browser

## Packages

Upload `dist\PixelPerch-Store-<version>.msix`. Device family: only Windows 10/11
Desktop (Microsoft's name for it). `MinVersion` in `AppxManifest.xml` says from
which Windows on: since 1.4.0 that is Windows 10, version 2004 (build 19041), the
oldest one the app runs on. Up to 1.3.0 it was Windows 11.

The package is x64 only. Windows 11 on ARM can run it by emulation; the program
made for ARM is on GitHub.

## Store listing: English (United States)

### Description

```text
PixelPerch puts a small pill at the top of your screen. Point at it, and it opens into an island with the things you use all day. Move away, and it is small again.

FREE ON GITHUB, PAID HERE
PixelPerch is open source, and the same app is free on GitHub. Buying it here supports its development and gives you automatic updates from the Store. If you already got it here for free, thank you for being early.

WHAT IS IN THE ISLAND
• Music: whatever plays on your PC, with a seek bar, volume and, if you like, synced lyrics, on the closed island too
• Search: apps, settings, Windows' own tools and files, with Alt+Space
• Calendar and reminders: write "call mum 6pm" and the island tells you then
• Clipboard history: paste, pin, search or drag out what you copied
• Quick Controls: volume, brightness, Wi-Fi, Bluetooth and more
• File shelf: drop files on the island, go to another folder, and drag them out again
• Tools: screenshots, and pictures, sound, video and documents into other formats
• Widgets: weather, your drives and a timer
• Wallpapers: pick one, or get a new one every day
• Notes, screen time, notifications, a small task manager, and links to AI assistants

Every tab can be switched off. Volume, brightness, Caps Lock and new notifications show in the island for a moment.

A DOCK, IF YOU WANT ONE
PixelPerch also has a glass dock that you can use in place of the Windows taskbar. It is off until you switch it on in Settings, Taskbar. While it is on, the Windows taskbar is hidden; switch the dock off and it is back.

ITS OWN START, SEARCH AND ALT+TAB
Three more parts, each with its own switch. Start shows the time over your wallpaper, the song that plays, your pinned apps and what you opened last. Search is a bar in the middle of the screen that grows with what it finds. Alt+Tab shows your live windows. Switch one off, and Windows' own is back.

PREVIEW FILES
Select a file in File Explorer and press Space to look at it.

PRIVATE
No account, no ads, no tracking. Your clipboard, notes and screen time stay on your PC, and their text is encrypted for your Windows account. Notifications are only shown, never saved; switch the tab off and they aren't read. The code is open for everyone to read.

GOOD TO KNOW
• For Windows 11, and Windows 10 version 2004 or later
• Windows 10 draws no blur, so the glass is a see-through tint there
• Converting documents needs Microsoft Office or LibreOffice on the PC; pictures, sound and video need nothing
• Weather, wallpapers and lyrics need the internet
• PixelPerch isn't made by or connected with Microsoft
```

### Short description

```text
A small pill at the top of your screen that opens into music, search, reminders, clipboard history, quick controls and more. With an optional glass dock. No account, no ads, no tracking.
```

### What's new in this version

The newest version's text; at most 1,500 characters.

```text
PixelPerch 1.4.3 repairs what didn't work on some PCs, and brings many wishes. Most of what is new is off at first.

New
• Folders in PixelPerch's own Start: drag one app onto another
• A search in Settings (Ctrl+F)
• Liquid Glass, a theme with a line of light around the edge
• Persian and Italian: 16 languages now
• The battery beside the time on the island
• A short popup for a new song, and a paused song can stay
• Wi-Fi networks, and all icons by the clock, on the dock
• The dock stays in view with Win+Tab
• The dock's clock can open the island's tabs
• Your own music players and timer minutes
• *.pdf and report* find files in Search

Fixed
• Wrong or flickering pictures on PCs with AMD graphics
• Windows 10: apps come back from the dock at once, and no icons by the clock are missing
• Notifications over fullscreen apps, when "Hide in fullscreen" is off
• Start opens where Windows' taskbar alignment says
• Start and Search open over apps run as administrator
• Events that go past midnight show in the calendar
• The volume shows at 100% too
```

### Product features (one per box)

```text
Music controls with seek bar and optional lyrics
Search for apps, settings and files
Calendar with reminders in plain words
Clipboard history with pins and search
Quick Controls for sound, brightness, Wi-Fi and Bluetooth
File shelf to carry files between folders
Screenshots and file conversion
Weather, drives and timer
Screen time that stays on your PC
Optional glass dock
File preview with the Space key
Its own Start, Search and Alt+Tab, if you want them
```

### Screenshots (Desktop)

All ten (the Store takes no more) from `python scripts\pictures.py store`, in order. For all languages at
once: put them in one folder with the listing's CSV (the only one there), name
them in it with the folder's name in front (`my_folder/01-start.png`, Microsoft's
rule), and import the folder: **Import listings**, **Import folder**. Captions:

1. `Its own Start`
2. `Alt+Tab with your live windows`
3. `Search that finds it as you type`
4. `Music in the island, and the optional dock below`
5. `Quick Controls`
6. `Calendar and reminders`
7. `Clipboard history`
8. `Weather, drives and a timer`
9. `Screenshots and converting files`
10. `Screen time`

Logos and trailers: leave them empty. The Store takes the logo from the package.

### Search terms (one per box)

```text
island
notch
dock
taskbar
clipboard history
music widget
quick search
```

### Copyright

```text
© 2026 Rover1218. MIT licence.
```

## Submission options

### Notes for certification

```text
No account or sign-in is needed.

Starting: after launch there is a small pill at the top centre of the screen, and an icon in the notification area. Point at the pill to open the island. Right-click the icon for Settings and Quit.

Notifications: the Notifications tab shows the ones Windows holds. Windows may ask for access. If it is refused, everything else still works. Switching the tab off in Settings, Tabs, ends the reading.

Dock: OFF by default. To test it, open Settings, Taskbar, and switch it on. The Windows taskbar is hidden while the dock is on. To get it back, switch the dock off there, or right-click the icon in the notification area, or quit or uninstall the app. A small helper process of the app also brings the taskbar back if the app ends unexpectedly. No Windows files are changed.

Start, Search and Alt+Tab: all three are OFF by default, and Windows' own work as always until the user chooses otherwise. To test them, switch the dock on, then in Settings, Taskbar, set "Start opens" and "Search opens" to PixelPerch, and in Settings, General, set "Alt+Tab shows" to PixelPerch. The Windows key and Win+S open them only while "With the Windows key too" is on, and Ctrl+Alt+Del and all other keys of Windows stay as they are. Set any of them back to Windows, or quit the app, and Windows' own is back at once. The power buttons in Start (Lock, Sleep, Hibernate, Shut down, Restart) do what those in Windows' Start do.

Quick Controls: each tile changes the Windows switch of the same name, only when the user clicks it, and the same way back with the next click. The first time the Wi-Fi list is opened, Windows may ask for access to location, because it counts the names of nearby networks as that. The app only shows the list; it never works out, saves or sends a location from it. The weather is for a place the user types. If access is refused, everything else still works.

Starting with Windows: uses the startupTask in the manifest. It can be switched off in the app's Settings, General, and in Windows Settings, Apps, Startup.

Files: everything is kept in the package's own local folder and goes away with the app. Updates come only from the Store.

Keyboard: Alt+Space opens search, Ctrl+Print Screen takes a screenshot; both can be changed or switched off in Settings. Space on a selected file in File Explorer shows a preview.
```

### Restricted capabilities: runFullTrust

```text
PixelPerch is a Win32 desktop app written in Rust and packaged as MSIX, so it needs full trust to run at all. It uses it to draw an always-on-top window at the top of the screen, for global hotkeys, the clipboard history, starting the user's apps from search, volume and brightness, converting files the user picks, and the optional dock with live window previews. It never asks for administrator rights.
```

## Afterwards

Click **Submit for certification**. Microsoft answers by mail, as a rule within a
few days. If they object to the dock, the island can go in without
it. If they object to a tile in Quick Controls, that one can open Windows'
Settings instead.
