// SPDX-License-Identifier: Apache-2.0

//! The texts that are shown without the web page: tray, notices and message boxes. The others are in `ui/src/texts.ts`.
//! Polish has the type of the English table, so a missing translation does not compile.

use std::sync::LazyLock;

use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// Primary language identifier of Polish in Windows.
const LANG_POLISH: u16 = 0x15;

pub struct Texts {
    /// Language code of the web page.
    pub language: &'static str,

    pub no_pad: &'static str,
    pub not_running: &'static str,
    /// Battery not known yet: Bluetooth sends it only after a moment.
    pub battery_unknown: &'static str,
    pub charging: &'static str,
    pub charged: &'static str,
    pub idle: fn(u64) -> String,
    /// The number of pads that can be turned off.
    pub turn_off_now: fn(usize) -> &'static str,
    pub turn_off_after: &'static str,
    pub minutes: fn(u16) -> String,
    pub never: &'static str,
    pub xbox_mode: &'static str,
    /// After a pad in the menu and the tooltip, when its Xbox controller does not work.
    pub xbox_failed: &'static str,
    pub driver_missing: &'static str,
    pub driver_broken: &'static str,
    /// After the first line of the menu, when the service takes no changes from this session.
    pub read_only: &'static str,
    pub settings: &'static str,
    pub close: &'static str,

    pub notice_charging: &'static str,
    pub notice_level: fn(u8) -> String,
    pub notice_charged: &'static str,
    pub notice_charged_text: &'static str,
    pub notice_low: &'static str,
    pub notice_left: fn(u8) -> String,
    pub notice_critical: &'static str,
    pub notice_connect: fn(u8) -> String,
    pub notice_not_turned_off: &'static str,

    pub webview_title: &'static str,
    pub webview_text: &'static str,
    pub webview_install: &'static str,
    pub webview_running: &'static str,
    pub webview_failed_title: &'static str,
    pub webview_failed_text: &'static str,
    pub webview_download: &'static str,

    pub driver_running: &'static str,
    pub driver_failed: &'static str,
    pub driver_restart: &'static str,
    pub driver_in_use_title: &'static str,
    pub driver_in_use_text: &'static str,

    pub install_running: &'static str,
    pub install_failed: &'static str,

    pub uninstall_title: &'static str,
    pub uninstall_text: &'static str,
    pub uninstall_remove_settings: &'static str,
    pub uninstall_confirm: &'static str,
    pub uninstall_driver_title: &'static str,
    pub uninstall_driver_text: &'static str,
    pub uninstall_driver_remove: &'static str,
    pub uninstall_driver_keep: &'static str,
    pub uninstall_running: &'static str,
    pub uninstall_done: &'static str,
    pub uninstall_failed: &'static str,

    /// The first version could not be removed, see `setup::old::Settled::OtherAccount`.
    pub old_kept: &'static str,

    pub not_elevated_title: &'static str,
    pub not_elevated_text: &'static str,

    pub cancel: &'static str,
    pub error_title: &'static str,
}

/// "45%", without a space, as Windows shows battery levels in both languages.
fn percent(value: u8) -> String {
    format!("{value}%")
}

const ENGLISH: Texts = Texts {
    language: "en",

    no_pad: "No pad",
    not_running: "PadTray is not running",
    battery_unknown: "battery ?",
    charging: "charging",
    charged: "charged",
    idle: |minutes| format!("idle {minutes} min"),
    turn_off_now: |count| {
        if count > 1 {
            "Turn the pads off now"
        } else {
            "Turn the pad off now"
        }
    },
    turn_off_after: "Turn off when idle",
    minutes: |minutes| format!("{minutes} min"),
    never: "Never",
    xbox_mode: "Xbox compatibility mode",
    xbox_failed: "Xbox controller not working",
    driver_missing: "The driver for the Xbox mode is missing. Install it in the settings",
    driver_broken: "The driver for the Xbox mode does not work. Repair it in the settings",
    read_only: "view only",
    settings: "Settings",
    close: "Hide icon until next sign-in",

    notice_charging: "The pad is charging",
    notice_level: |value| format!("Battery at {}", percent(value)),
    notice_charged: "The pad is fully charged",
    notice_charged_text: "You can unplug the cable",
    notice_low: "The pad's battery is low",
    notice_left: |value| format!("{} left", percent(value)),
    notice_critical: "The pad's battery is almost empty",
    notice_connect: |value| format!("{} left. Connect the cable", percent(value)),
    notice_not_turned_off: "The pad could not be turned off",

    webview_title: "PadTray needs Microsoft Edge WebView2",
    webview_text: "This free part of Windows shows the window of PadTray, and this PC does not have it. It is \
                   downloaded from Microsoft when you choose Install.",
    webview_install: "Install",
    webview_running: "Installing WebView2",
    webview_failed_title: "WebView2 could not be installed",
    webview_failed_text: "Check the internet connection and start PadTray again, or install WebView2 from Microsoft's page.",
    webview_download: "Open the page",

    driver_running: "Installing the driver for the Xbox mode",
    driver_failed: "The driver for the Xbox mode could not be installed",
    driver_restart: "Restart the PC to use the Xbox mode",
    driver_in_use_title: "Another program still uses the old driver",
    driver_in_use_text: "Restart the PC. Then install the driver for the Xbox mode in the settings of PadTray.",

    install_running: "Installing PadTray",
    install_failed: "PadTray could not be installed",

    uninstall_title: "Uninstall PadTray?",
    uninstall_text: "Your pads keep working. The Xbox controller added by PadTray disappears.",
    uninstall_remove_settings: "Also remove the settings and logs",
    uninstall_confirm: "Uninstall",
    uninstall_driver_title: "Also remove the driver for the Xbox mode?",
    uninstall_driver_text: "PadTray installed ViGEmBus. Keep it if another program uses it, for example DS4Windows.",
    uninstall_driver_remove: "Remove",
    uninstall_driver_keep: "Keep",
    uninstall_running: "Uninstalling",
    uninstall_done: "PadTray was uninstalled",
    uninstall_failed: "PadTray could not be uninstalled",

    old_kept: "The old PadTray was not removed from the startup programs, because Windows gave the rights of another \
               account. Remove it in Task Manager, under Startup apps.",

    not_elevated_title: "Administrator rights are needed",
    not_elevated_text: "Windows started PadTray without them. Sign in with an administrator account, or ask an \
                        administrator to do this.",

    cancel: "Cancel",
    error_title: "Something went wrong",
};

const POLISH: Texts = Texts {
    language: "pl",

    no_pad: "Brak pada",
    not_running: "PadTray nie działa",
    battery_unknown: "bateria ?",
    charging: "ładuje się",
    charged: "naładowany",
    idle: |minutes| format!("bezczynny od {minutes} min"),
    turn_off_now: |count| {
        if count > 1 {
            "Wyłącz pady teraz"
        } else {
            "Wyłącz pada teraz"
        }
    },
    turn_off_after: "Wyłączaj po czasie bezczynności",
    minutes: |minutes| format!("{minutes} min"),
    never: "Nigdy",
    xbox_mode: "Tryb zgodności z Xbox",
    xbox_failed: "kontroler Xbox nie działa",
    driver_missing: "Brakuje sterownika trybu Xbox. Zainstaluj go w ustawieniach",
    driver_broken: "Sterownik trybu Xbox nie działa. Napraw go w ustawieniach",
    read_only: "tylko podgląd",
    settings: "Ustawienia",
    close: "Ukryj ikonę do następnego logowania",

    notice_charging: "Pad się ładuje",
    notice_level: |value| format!("Bateria: {}", percent(value)),
    notice_charged: "Pad jest naładowany",
    notice_charged_text: "Możesz odłączyć kabel",
    notice_low: "Słaba bateria pada",
    notice_left: |value| format!("Zostało {}", percent(value)),
    notice_critical: "Bateria pada prawie rozładowana",
    notice_connect: |value| format!("Zostało {}. Podłącz kabel", percent(value)),
    notice_not_turned_off: "Nie udało się wyłączyć pada",

    webview_title: "PadTray potrzebuje składnika Microsoft Edge WebView2",
    webview_text: "Ten bezpłatny składnik systemu Windows wyświetla okno PadTray, a na tym komputerze go nie ma. Po \
                   wybraniu „Zainstaluj” zostanie pobrany z serwerów Microsoftu.",
    webview_install: "Zainstaluj",
    webview_running: "Instalowanie WebView2",
    webview_failed_title: "Nie udało się zainstalować WebView2",
    webview_failed_text: "Sprawdź połączenie z internetem i uruchom PadTray ponownie albo zainstaluj WebView2 ze strony \
                          Microsoftu.",
    webview_download: "Otwórz stronę",

    driver_running: "Instalowanie sterownika trybu Xbox",
    driver_failed: "Nie udało się zainstalować sterownika trybu Xbox",
    driver_restart: "Uruchom ponownie komputer, żeby korzystać z trybu Xbox",
    driver_in_use_title: "Inny program nadal używa starego sterownika",
    driver_in_use_text: "Uruchom ponownie komputer, a potem zainstaluj sterownik trybu Xbox w ustawieniach PadTray.",

    install_running: "Instalowanie PadTray",
    install_failed: "Nie udało się zainstalować PadTray",

    uninstall_title: "Odinstalować PadTray?",
    uninstall_text: "Pady będą działać jak dotąd. Kontroler Xbox dodany przez PadTray zniknie.",
    uninstall_remove_settings: "Usuń też ustawienia i dzienniki",
    uninstall_confirm: "Odinstaluj",
    uninstall_driver_title: "Usunąć też sterownik trybu Xbox?",
    uninstall_driver_text: "PadTray zainstalował sterownik ViGEmBus. Zostaw go, jeśli korzysta z niego inny program, na przykład \
                            DS4Windows.",
    uninstall_driver_remove: "Usuń",
    uninstall_driver_keep: "Zostaw",
    uninstall_running: "Odinstalowywanie",
    uninstall_done: "Odinstalowano PadTray",
    uninstall_failed: "Nie udało się odinstalować PadTray",

    old_kept: "Starej wersji PadTray nie usunięto z autostartu, bo Windows udzielił uprawnień innego konta. Usuń ją w \
               Menedżerze zadań, w zakładce Aplikacje autostartu.",

    not_elevated_title: "Potrzebne są uprawnienia administratora",
    not_elevated_text: "System Windows uruchomił PadTray bez nich. Zaloguj się na konto administratora albo poproś o to \
                        administratora.",

    cancel: "Anuluj",
    error_title: "Coś poszło nie tak",
};

/// Texts in the display language of the user, English if it is neither English nor Polish.
pub fn texts() -> &'static Texts {
    static TEXTS: LazyLock<Texts> = LazyLock::new(|| {
        // SAFETY: Has no requirements.
        let language = unsafe { GetUserDefaultUILanguage() };
        // The lower ten bits are the language, the rest is the country.
        if language & 0x3FF == LANG_POLISH {
            POLISH
        } else {
            ENGLISH
        }
    });
    &TEXTS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_texts() {
        assert_eq!((POLISH.notice_left)(25), "Zostało 25%");
        assert_eq!((ENGLISH.notice_level)(45), "Battery at 45%");
        assert_eq!((POLISH.idle)(7), "bezczynny od 7 min");
        assert_eq!((POLISH.turn_off_now)(2), "Wyłącz pady teraz");
    }
}
