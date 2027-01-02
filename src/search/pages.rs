//! Windows' settings pages and its older tools, under their names and what
//! people call them.

pub struct Page {
    /// In English: shown with `tr`, and found by either.
    pub name: &'static str,
    /// Other words for it, with commas between.
    pub also: &'static str,
    pub address: &'static str,
}

const fn page(name: &'static str, also: &'static str, address: &'static str) -> Page {
    Page { name, also, address }
}

pub const PAGES: &[Page] = &[
    page(k!("Settings"), "windows settings,control panel,налаштування windows,панель керування", "ms-settings:"),
    page(k!("Display"), "screen,resolution,scale,monitor,екран,роздільна здатність,масштаб,монітор", "ms-settings:display"),
    page(k!("Night light"), "blue light,warm,нічне світло,фільтр синього", "ms-settings:nightlight"),
    page(k!("Sound"), "volume,speakers,audio,output,гучність,динаміки,аудіо,вивід", "ms-settings:sound"),
    page(k!("Microphone"), "mic,input,recording,мікрофон,запис", crate::taskbar::tray::MIC_SETTINGS),
    page(k!("Volume mixer"), "app volume,гучність застосунків,мікшер гучності", "ms-settings:apps-volume"),
    page(k!("Notifications"), "do not disturb,focus,сповіщення,не турбувати,фокусування", "ms-settings:notifications"),
    page(k!("Power and battery"), "sleep,energy saver,power mode,сон,енергозбереження,режим живлення,акумулятор", "ms-settings:powersleep"),
    page(k!("Storage"), "disk space,free up,clean,місце на диску,звільнити місце,очищення", "ms-settings:storagesense"),
    page(k!("Multitasking"), "snap,desktops,alt tab,багатозадачність,прив'язка вікон,робочі столи", "ms-settings:multitasking"),
    page(k!("Clipboard settings"), "clipboard history,буфер обміну,історія буфера обміну", "ms-settings:clipboard"),
    page(k!("Remote Desktop"), "rdp,віддалений робочий стіл", "ms-settings:remotedesktop"),
    page(k!("About this PC"), "pc name,version,ram,processor,specs,ім'я пк,версія,оперативна пам'ять,процесор,характеристики", "ms-settings:about"),
    page(k!("Bluetooth and devices"), "bluetooth,headphones,pair,навушники,сполучення", "ms-settings:bluetooth"),
    page(k!("Printers and scanners"), "print,scan,принтер,друк,сканер", "ms-settings:printers"),
    page(k!("Mouse"), "pointer speed,scroll,миша,швидкість вказівника,прокручування", "ms-settings:mousetouchpad"),
    page(k!("Touchpad"), "gestures,trackpad,сенсорна панель,жести,тачпад", "ms-settings:devices-touchpad"),
    page(k!("Typing"), "keyboard,autocorrect,введення тексту,клавіатура,автовиправлення", "ms-settings:typing"),
    page(k!("Camera"), "webcam,вебкамера", "ms-settings:camera"),
    page(k!("Network and internet"), "internet,ethernet,інтернет,мережа", "ms-settings:network-status"),
    page(k!("Wi-Fi"), "wifi,wireless,вайфай,бездротова мережа", "ms-settings:network-wifi"),
    page(k!("VPN"), "", "ms-settings:network-vpn"),
    page(k!("Mobile hotspot"), "tethering,share internet,мобільна точка доступу,роздача інтернету", "ms-settings:network-mobilehotspot"),
    page(k!("Airplane mode"), "flight mode,режим польоту", "ms-settings:network-airplanemode"),
    page(k!("Data usage"), "", "ms-settings:datausage"),
    page(k!("Background"), "wallpaper,desktop picture,шпалери,зображення робочого стола", "ms-settings:personalization-background"),
    page(k!("Colors"), "dark mode,light mode,accent,transparency,темний режим,світлий режим,акцент,прозорість", "ms-settings:colors"),
    page(k!("Themes"), "desktop icons,теми,піктограми робочого стола", "ms-settings:themes"),
    page(k!("Lock screen"), "screen saver,екран блокування,заставка", "ms-settings:lockscreen"),
    page(k!("Start settings"), "start menu,меню пуск,пуск", "ms-settings:personalization-start"),
    page(k!("Taskbar settings"), "taskbar,панель завдань,таскбар", "ms-settings:taskbar"),
    page(k!("Fonts"), "typeface,шрифт,шрифти", "ms-settings:fonts"),
    page(k!("Installed apps"), "uninstall,remove app,programs,add or remove programs,apps and features,встановлені застосунки,видалити застосунок,програми,додати або видалити програми", "ms-settings:appsfeatures"),
    page(k!("Default apps"), "default browser,open with,програми за замовчуванням,браузер за замовчуванням,відкрити за допомогою", "ms-settings:defaultapps"),
    page(k!("Startup apps"), "autostart,open at sign in,автозапуск,запуск під час входу", "ms-settings:startupapps"),
    page(k!("Your info"), "account,profile picture,обліковий запис,фото профілю", "ms-settings:yourinfo"),
    page(k!("Sign-in options"), "password,pin,fingerprint,face,пароль,pin,відбиток пальця,розпізнавання обличчя", "ms-settings:signinoptions"),
    page(k!("Date and time"), "clock,time zone,годинник,часовий пояс", "ms-settings:dateandtime"),
    page(k!("Language and region"), "keyboard language,мова,регіон,мова клавіатури", "ms-settings:regionlanguage"),
    page(k!("Game Mode"), "gaming,ігровий режим,ігри", "ms-settings:gaming-gamemode"),
    page(k!("Accessibility"), "ease of access,спеціальні можливості,доступність", "ms-settings:easeofaccess"),
    page(k!("Text size"), "bigger text,розмір тексту,збільшити текст", "ms-settings:easeofaccess-display"),
    page(k!("Magnifier"), "zoom,екранна лупа,збільшення", "ms-settings:easeofaccess-magnifier"),
    page(k!("Privacy and security"), "permissions,конфіденційність,безпека,дозволи", "ms-settings:privacy"),
    page(k!("Windows Security"), "virus,antivirus,defender,firewall,вірус,антивірус,захисник,брандмауер", "windowsdefender:"),
    page(k!("Location"), "gps,розташування", "ms-settings:privacy-location"),
    page(k!("Windows Update"), "updates,оновлення windows,оновлення", "ms-settings:windowsupdate"),
    page(k!("Recovery"), "reset this pc,відновлення,скинути цей пк", "ms-settings:recovery"),
    page(k!("Troubleshoot"), "fix problems,усунення неполадок,виправити проблеми", "ms-settings:troubleshoot"),
    page(k!("Activation"), "product key,license,ключ продукту,ліцензія", "ms-settings:activation"),
];

/// Windows' own tools that its app list leaves out: the address is a file in
/// its System32 folder. Services, Event Viewer and the like are in that list.
pub const TOOLS: &[Page] = &[
    page(k!("Device Manager"), "devmgmt.msc,drivers,hardware,диспетчер пристроїв,драйвери,обладнання", "devmgmt.msc"),
    page(k!("Disk Management"), "diskmgmt.msc,partitions,format a drive,drive letter,керування дисками,розділи,форматувати диск,літера диска", "diskmgmt.msc"),
    page(k!("Environment variables"), "path variable,system variables,advanced system settings,змінні середовища,змінна path,системні змінні,додаткові параметри системи", "SystemPropertiesAdvanced.exe"),
    page(k!("System properties"), "sysdm.cpl,computer name,domain,властивості системи,ім'я комп'ютера,домен", "sysdm.cpl"),
    page(k!("Windows features"), "optionalfeatures,turn windows features on or off,hyper-v,wsl,компоненти windows,додаткові компоненти,увімкнути компоненти windows", "OptionalFeatures.exe"),
    page(k!("Programs and Features"), "appwiz.cpl,add or remove programs,uninstall a program,програми та компоненти,встановлені програми,видалити програму", "appwiz.cpl"),
    page(k!("Network connections"), "ncpa.cpl,network adapters,мережеві підключення,мережеві адаптери", "ncpa.cpl"),
    page(k!("Sound devices"), "mmsys.cpl,playback devices,recording devices,звукові пристрої,пристрої відтворення,пристрої запису", "mmsys.cpl"),
    page(k!("Power plans"), "powercfg.cpl,power options,плани живлення,параметри живлення", "powercfg.cpl"),
    // Not in Windows Home.
    page(k!("Group Policy"), "gpedit.msc,local group policy editor,групова політика,локальна групова політика", "gpedit.msc"),
    page(k!("Local Security Policy"), "secpol.msc,локальна політика безпеки", "secpol.msc"),
];

/// The settings page or tool at `address`.
pub fn at(address: &str) -> Option<&'static Page> {
    PAGES.iter().chain(TOOLS).find(|p| p.address == address)
}

/// A tool's full path, when this Windows has it; `None` for a settings page.
pub fn tool_path(address: &str) -> Option<String> {
    TOOLS.iter().any(|t| t.address == address).then(|| crate::controls::system::system32(address)).flatten()
        .filter(|p| std::path::Path::new(p).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_plain_file_names_and_open_from_windows_own_folder() {
        for t in TOOLS {
            assert!(!t.address.contains(['\\', '/', ':', ' ']), "{}", t.address);
            assert!(at(t.address).is_some());
        }
        let path = tool_path("devmgmt.msc").expect("in every Windows");
        assert!(path.to_lowercase().ends_with(r"\system32\devmgmt.msc"), "{path}");
        assert_eq!(tool_path("ms-settings:display"), None);
        assert_eq!(tool_path("cmd.exe"), None, "only what is listed");
    }

    #[test]
    fn every_page_has_a_name_and_an_address_of_its_own() {
        let mut seen = std::collections::HashSet::new();
        for p in PAGES {
            assert!(!p.name.is_empty() && p.address.contains(':'), "{}", p.name);
            assert!(seen.insert(p.address), "{} twice", p.address);
            assert!(p.also.is_empty() || p.also.split(',').all(|w| !w.trim().is_empty() && w.trim() == w), "{}", p.name);
        }
    }
}
