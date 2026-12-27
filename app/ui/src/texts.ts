// SPDX-License-Identifier: Apache-2.0

// Every text of the interface. Polish has the type of the English table, so a missing translation does not compile.

import { isUnnumbered } from "./version";
import type { ErrorCode, Language, SetupStep } from "./backend";

interface Explained {
  title: string;
  advice: string;
}

type Explanations = Record<ErrorCode, Explained>;

const errors: Explanations = {
  notRunning: {
    title: "PadTray is not running",
    advice: "Start it with the button at the top, then try again.",
  },
  notAllowed: {
    title: "Administrator rights are needed",
    advice: "Windows asks for them when you install or uninstall PadTray.",
  },
  readOnly: {
    title: "This window can only look",
    advice: "Only the user at the screen of this PC, or an administrator, can change PadTray.",
  },
  startRefused: {
    title: "PadTray could not be started",
    advice: "Windows did not allow it. Restart the PC; if that does not help, install PadTray again.",
  },
  noLog: {
    title: "There is no log yet",
    advice: "PadTray writes it while it runs. Start it, then look again.",
  },
  cannotTurnOff: {
    title: "The pad could not be turned off",
    advice: "Only a pad connected by Bluetooth can be turned off. Check that Bluetooth is on.",
  },
  serviceBeingRemoved: {
    title: "Windows is still removing the old service",
    advice: "Close the Services window if it is open, or restart Windows. Then try again.",
  },
  setupFileChanged: {
    title: "The setup file was changed while it ran",
    advice: "Download PadTray again and open the new file.",
  },
  setupBroken: {
    title: "Installation failed",
    advice: "PadTray may not work now. Restart the PC and install it again.",
  },
  other: {
    title: "Something went wrong",
    advice: "Try again. If it keeps happening, the log may say why.",
  },
};

const en = {
  productName: "PadTray",
  cancel: "Cancel",
  tryAgain: "Try again",
  details: "Details",
  loading: "Loading",
  dismiss: "Dismiss",
  readOnly: "Only the user at the screen of this PC, or an administrator, can change PadTray. This window can only look.",

  status: {
    label: "Status",
    pads: (count: number) => (count === 1 ? "A pad is connected" : `${count} pads are connected`),
    padsHint: "PadTray looks after the battery and turns idle pads off.",
    noPad: "No pad connected",
    noPadHint: "Connect a DualSense by cable or Bluetooth, or turn it on with the PS button.",
    starting: "Starting",
    startingHint: "This takes a few seconds.",
    stopping: "Stopping",
    stoppingHint: "PadTray is closing. It starts again when an icon or this window asks for it.",
    stopped: "PadTray is not running",
    stoppedHint: "Pads are not looked after until it runs.",
    notInstalled: "PadTray is not installed",
    notInstalledHint: "Open the setup file to install it.",
    noAnswer: "PadTray does not answer",
    noAnswerHint: "It runs, but does not say how the pads are. The log may say why.",
    start: "Start",
    openLog: "Open log",
  },

  pads: {
    heading: "Pads",
    usb: "Cable",
    bluetooth: "Bluetooth",
    off: "Turned off",
    idle: (minutes: number) => (minutes < 1 ? "In use" : `Idle for ${minutes} min`),
    battery: (percent: number) => `${percent}%`,
    batteryUnknown: "Battery not known yet",
    charging: "Charging",
    full: "Fully charged",
    turnOff: "Turn off",
    xboxStarting: "Adding the Xbox controller",
    xboxOn: "Games see an Xbox controller",
    xboxFailed: "The Xbox controller does not work. PadTray tries again.",
  },

  settings: {
    heading: "Settings",
    idle: "Turn off when idle",
    idleHint: "Only pads connected by Bluetooth. A pad on a cable charges and stays on.",
    minutes: (minutes: number) => `${minutes} min`,
    never: "Never",
    notices: "Battery notices",
    noticesHint: "Low battery, charging and fully charged, shown at the top of the screen, also over games.",
    startWithWindows: "Start with Windows",
    startWithWindowsHint: "PadTray looks after the pads from the start of the PC, also before you sign in.",
  },

  xbox: {
    heading: "Xbox compatibility",
    mode: "Xbox compatibility mode",
    modeHint:
      "For games that do not support the DualSense: each pad appears as an Xbox 360 controller, and games do not see the pad itself. Adaptive triggers, the motion sensor, the touchpad, the mute button and the back buttons of the Edge do not work then.",
    driverMissing: "The driver for the Xbox mode is missing",
    driverMissingHint: "It comes with PadTray and is installed in a moment. Windows asks for permission.",
    driverInstall: "Install driver",
    driverBroken: "The driver for the Xbox mode does not work",
    driverBrokenHint: "Restart the PC first. If that does not help, choose Repair driver.",
    driverRepair: "Repair driver",
    driverOutdated: (version: string | null) => (version ? `Older driver: ViGEmBus ${version}` : "Older ViGEmBus driver"),
    driverOutdatedHint: "It works, but a newer one has fixed problems. Close other programs that use it first, for example DS4Windows.",
    driverUpdate: "Update",
    hidingLimit:
      "Programs that had the pad open before the mode was turned on, such as Steam, DS4Windows or a browser tab that uses pads, still see it. Close them, then turn the mode off and on.",
  },

  more: {
    heading: "More",
    turnOffAll: "Turn off all pads",
    turnOffAllHint: "Like holding the PS button, for every pad connected by Bluetooth.",
    turnOffAllButton: "Turn off",
    logs: "Log",
    open: "Open",
    about: (version: string) => (isUnnumbered(version) ? "PadTray" : `PadTray ${version}`),
    aboutHint: "Free software under the Apache License 2.0.",
    licences: "Licences",
    website: "Project website",
    uninstall: "Uninstall PadTray",
    uninstallButton: "Uninstall",
  },

  setup: {
    intro: "Shows the battery of your DualSense next to the clock, warns before it runs out and turns it off when it is not used.",
    install: "Install",
    installHint: "Windows asks for permission.",
    update: "Update",
    updateTitle: "A new version",
    updateHint: (installed: string, version: string) =>
      `Version ${installed} is installed. This file contains version ${version}. Your settings are kept.`,
    older: "Install older version",
    olderTitle: "An older version",
    olderHint: (installed: string, version: string) => `Version ${installed} is installed, which is newer than ${version}.`,
    replaceHint: "PadTray is installed already. Your settings are kept.",
    old: "The old PadTray starts with Windows",
    oldHint: (path: string) => `${path} is the first version of PadTray, without a service.`,
    removeOld: "Take it out of the startup programs and close it. Its files stay on the disk.",
    oldKept:
      "The old PadTray was not removed from the startup programs, because Windows gave the rights of another account. Remove it in Task Manager, under Startup apps.",
    refused: "Permission was not given. Try again and choose Yes.",
    steps: {
      preparing: "Preparing",
      closing_old_version: "Closing the running version",
      copying_files: "Copying files",
      registering: "Setting up Windows",
      starting_service: "Starting PadTray",
      installing_driver: "Installing the driver for the Xbox mode",
      starting_tray: "Starting the icon next to the clock",
      rolling_back: "Undoing the changes",
    } satisfies Record<SetupStep, string>,
    done: "Installed",
    doneHint: "The settings are opening.",
    driverRestart: "Restart the PC to use the Xbox mode. Everything else works already.",
    driverInUse:
      "Another program still uses the old driver for the Xbox mode. Restart the PC, then install the driver in the settings. Everything else works already.",
    driverFailed:
      "The driver for the Xbox mode could not be installed. Everything else works. You can try again in the settings.",
    close: "Close",
    failed: "Installation failed",
    failedHint: "Nothing was changed. Try again.",
    failedUpdateHint: "The previous version was left unchanged. Try again.",
    version: (version: string) => `Version ${version}`,
  },

  errors,
};

export type Texts = typeof en;

const pl: Texts = {
  productName: "PadTray",
  cancel: "Anuluj",
  tryAgain: "Spróbuj ponownie",
  details: "Szczegóły",
  loading: "Wczytywanie",
  dismiss: "Zamknij komunikat",
  readOnly:
    "Zmieniać PadTray może tylko użytkownik przy tym komputerze albo administrator. W tym oknie można tylko oglądać.",

  status: {
    label: "Stan",
    pads: (count: number) => (count === 1 ? "Pad jest połączony" : `Połączone pady: ${count}`),
    padsHint: "PadTray pilnuje baterii i wyłącza nieużywane pady.",
    noPad: "Brak połączonego pada",
    noPadHint: "Podłącz DualSense kablem lub przez Bluetooth albo włącz go przyciskiem PS.",
    starting: "Uruchamianie",
    startingHint: "To potrwa kilka sekund.",
    stopping: "Zatrzymywanie",
    stoppingHint: "PadTray się zamyka. Uruchomi się ponownie, gdy poprosi o to ikona albo to okno.",
    stopped: "PadTray nie działa",
    stoppedHint: "Dopóki nie działa, nikt nie pilnuje padów.",
    notInstalled: "PadTray nie jest zainstalowany",
    notInstalledHint: "Otwórz plik instalacyjny, żeby go zainstalować.",
    noAnswer: "PadTray nie odpowiada",
    noAnswerHint: "Działa, ale nie podaje stanu padów. Przyczynę może wskazać dziennik.",
    start: "Uruchom",
    openLog: "Otwórz dziennik",
  },

  pads: {
    heading: "Pady",
    usb: "Kabel",
    bluetooth: "Bluetooth",
    off: "Wyłączony",
    idle: (minutes: number) => (minutes < 1 ? "W użyciu" : `Bezczynny od ${minutes} min`),
    battery: (percent: number) => `${percent}%`,
    batteryUnknown: "Stan baterii jeszcze nieznany",
    charging: "Ładowanie",
    full: "Naładowany",
    turnOff: "Wyłącz",
    xboxStarting: "Dodawanie kontrolera Xbox",
    xboxOn: "Gry widzą kontroler Xbox",
    xboxFailed: "Kontroler Xbox nie działa. PadTray spróbuje ponownie.",
  },

  settings: {
    heading: "Ustawienia",
    idle: "Wyłączaj po czasie bezczynności",
    idleHint: "Tylko pady połączone przez Bluetooth. Pad na kablu ładuje się i pozostaje włączony.",
    minutes: (minutes: number) => `${minutes} min`,
    never: "Nigdy",
    notices: "Komunikaty o baterii",
    noticesHint: "Słaba bateria, ładowanie i pełne naładowanie – u góry ekranu, także nad grami.",
    startWithWindows: "Uruchamiaj razem z Windows",
    startWithWindowsHint: "PadTray pilnuje padów od uruchomienia komputera, także przed zalogowaniem.",
  },

  xbox: {
    heading: "Zgodność z Xbox",
    mode: "Tryb zgodności z Xbox",
    modeHint:
      "Dla gier, które nie obsługują pada DualSense: każdy pad jest widoczny jako kontroler Xbox 360, a samego pada gry nie widzą. Panel dotykowy i przycisk wyciszenia wtedy nie działają, podobnie jak adaptacyjne triggery, czujnik ruchu i tylne przyciski Edge.",
    driverMissing: "Brakuje sterownika trybu Xbox",
    driverMissingHint: "Jest częścią PadTray, a instalacja potrwa chwilę. Windows poprosi o zgodę.",
    driverInstall: "Zainstaluj sterownik",
    driverBroken: "Sterownik trybu Xbox nie działa",
    driverBrokenHint: "Najpierw uruchom ponownie komputer. Jeśli to nie pomoże, użyj przycisku „Napraw sterownik”.",
    driverRepair: "Napraw sterownik",
    driverOutdated: (version: string | null) =>
      version ? `Starszy sterownik: ViGEmBus ${version}` : "Starszy sterownik ViGEmBus",
    driverOutdatedHint:
      "Działa, ale w nowszym poprawiono błędy. Przed aktualizacją zamknij inne programy, które go używają, na przykład DS4Windows.",
    driverUpdate: "Zaktualizuj",
    hidingLimit:
      "Programy, które miały pada otwartego przed włączeniem trybu, na przykład Steam, DS4Windows albo karta przeglądarki używająca padów, nadal go widzą i mogą widzieć oba kontrolery. Zamknij je, a potem wyłącz i włącz tryb.",
  },

  more: {
    heading: "Więcej",
    turnOffAll: "Wyłącz wszystkie pady",
    turnOffAllHint: "Jak przytrzymanie przycisku PS, dla każdego pada połączonego przez Bluetooth.",
    turnOffAllButton: "Wyłącz",
    logs: "Dziennik",
    open: "Otwórz",
    about: (version: string) => (isUnnumbered(version) ? "PadTray" : `PadTray ${version}`),
    aboutHint: "Wolne oprogramowanie na licencji Apache 2.0.",
    licences: "Licencje",
    website: "Strona projektu",
    uninstall: "Odinstaluj PadTray",
    uninstallButton: "Odinstaluj",
  },

  setup: {
    intro: "Pokazuje stan baterii pada DualSense obok zegara, ostrzega, zanim się rozładuje, i wyłącza nieużywanego pada.",
    install: "Zainstaluj",
    installHint: "Windows poprosi o zgodę.",
    update: "Zaktualizuj",
    updateTitle: "Nowa wersja",
    updateHint: (installed: string, version: string) =>
      `Zainstalowana jest wersja ${installed}. Ten plik zawiera wersję ${version}. Ustawienia zostaną zachowane.`,
    older: "Zainstaluj starszą wersję",
    olderTitle: "Starsza wersja",
    olderHint: (installed: string, version: string) =>
      `Zainstalowana jest wersja ${installed}, nowsza niż ${version}.`,
    replaceHint: "PadTray jest już zainstalowany. Ustawienia zostaną zachowane.",
    old: "Stara wersja PadTray uruchamia się razem z Windows",
    oldHint: (path: string) => `${path} to pierwsza wersja PadTray, bez usługi.`,
    removeOld: "Usuń ją z autostartu i zamknij. Jej pliki zostaną na dysku.",
    oldKept:
      "Starej wersji PadTray nie usunięto z autostartu, bo Windows udzielił uprawnień innego konta. Usuń ją w Menedżerze zadań, w zakładce Aplikacje autostartu.",
    refused: "Nie wyrażono zgody. Spróbuj ponownie i wybierz „Tak”.",
    steps: {
      preparing: "Przygotowywanie",
      closing_old_version: "Zamykanie działającej wersji",
      copying_files: "Kopiowanie plików",
      registering: "Konfigurowanie Windows",
      starting_service: "Uruchamianie PadTray",
      installing_driver: "Instalowanie sterownika trybu Xbox",
      starting_tray: "Uruchamianie ikony obok zegara",
      rolling_back: "Cofanie zmian",
    },
    done: "Zainstalowano",
    doneHint: "Otwierają się ustawienia.",
    driverRestart: "Uruchom ponownie komputer, żeby korzystać z trybu Xbox. Reszta już działa.",
    driverInUse:
      "Inny program nadal używa starego sterownika trybu Xbox. Uruchom ponownie komputer, a potem zainstaluj sterownik w ustawieniach. Reszta już działa.",
    driverFailed:
      "Nie udało się zainstalować sterownika trybu Xbox. Reszta działa. Możesz spróbować ponownie w ustawieniach.",
    close: "Zamknij",
    failed: "Instalacja nie powiodła się",
    failedHint: "Nic nie zostało zmienione. Spróbuj ponownie.",
    failedUpdateHint: "Poprzednia wersja pozostała bez zmian. Spróbuj ponownie.",
    version: (version: string) => `Wersja ${version}`,
  },

  errors: {
    notRunning: {
      title: "PadTray nie działa",
      advice: "Uruchom go przyciskiem na górze i spróbuj ponownie.",
    },
    notAllowed: {
      title: "Potrzebne są uprawnienia administratora",
      advice: "Windows prosi o nie przy instalowaniu i odinstalowywaniu PadTray.",
    },
    readOnly: {
      title: "W tym oknie można tylko oglądać",
      advice: "Zmieniać PadTray może tylko użytkownik przy tym komputerze albo administrator.",
    },
    startRefused: {
      title: "Nie udało się uruchomić PadTray",
      advice: "Windows na to nie pozwolił. Uruchom ponownie komputer; jeśli to nie pomoże, zainstaluj PadTray jeszcze raz.",
    },
    noLog: {
      title: "Dziennika jeszcze nie ma",
      advice: "PadTray zapisuje go w trakcie działania. Uruchom go i zajrzyj ponownie.",
    },
    cannotTurnOff: {
      title: "Nie udało się wyłączyć pada",
      advice: "Wyłączyć można tylko pada połączonego przez Bluetooth. Sprawdź, czy Bluetooth jest włączony.",
    },
    serviceBeingRemoved: {
      title: "Windows jeszcze usuwa starą usługę",
      advice: "Zamknij okno Usługi, jeśli jest otwarte, albo uruchom ponownie Windows. Potem spróbuj jeszcze raz.",
    },
    setupFileChanged: {
      title: "Plik instalacyjny zmienił się w trakcie instalacji",
      advice: "Pobierz PadTray ponownie i otwórz nowy plik.",
    },
    setupBroken: {
      title: "Instalacja nie powiodła się",
      advice: "PadTray może teraz nie działać. Uruchom ponownie komputer i zainstaluj go jeszcze raz.",
    },
    other: {
      title: "Coś poszło nie tak",
      advice: "Spróbuj ponownie. Jeśli to się powtarza, przyczynę może wskazać dziennik.",
    },
  },
};

export const texts: Record<Language, Texts> = { en, pl };
