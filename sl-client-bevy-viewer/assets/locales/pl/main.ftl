# Polish bundle. The plural case that motivates using Fluent at all: Polish has
# four CLDR categories — `one` (1), `few` (2-4, 22-24, …), `many` (0, 5-21, …)
# and `other` (fractions) — which the reference viewer's three-language
# `getCountString` cannot express. Fluent picks the branch from the numeric
# argument's CLDR rule for `pl`, so this is correct where the reference is not.

ui-ellipsis = …

i18n-demo-title = Internacjonalizacja

language-name = Polski

greeting = Cześć, { $name }!

items-selected =
    { $count ->
        [one] Zaznaczono { $count } element
        [few] Zaznaczono { $count } elementy
        [many] Zaznaczono { $count } elementów
       *[other] Zaznaczono { $count } elementu
    }

friend-status =
    { $gender ->
        [male] On jest online
        [female] Ona jest online
       *[other] Są online
    }

## The inventory window (viewer-inventory-*).

inventory-title = Ekwipunek
inventory-tab-everything = Wszystko
inventory-tab-recent = Ostatnie
inventory-tab-worn = Noszone
inventory-expand-all = Rozwiń wszystko
inventory-collapse-all = Zwiń wszystko

## The emoji-picker floater (viewer-emoji-picker-floater).

emoji-picker-title = Emoji
## The inventory filters floater (viewer-inventory-advanced-filters).

inventory-filters-title = Filtry ekwipunku
inventory-filter-animations = Animacje
inventory-filter-calling-cards = Wizytówki
inventory-filter-clothing = Ubrania
inventory-filter-gestures = Gesty
inventory-filter-landmarks = Landmarki
inventory-filter-materials = Materiały
inventory-filter-notecards = Notki
inventory-filter-objects = Obiekty
inventory-filter-scripts = Skrypty
inventory-filter-sounds = Dźwięki
inventory-filter-textures = Tekstury
inventory-filter-snapshots = Zdjęcia
inventory-filter-settings = Ustawienia środowiska
inventory-filter-all = Wszystkie
inventory-filter-none = Żadne
inventory-filter-worn = Tylko noszone
inventory-filter-since-login = Od zalogowania
inventory-filter-newer-than = Nowsze niż
inventory-filter-older-than = Starsze niż
inventory-filter-hours-label = Godziny
inventory-filter-days-label = Dni
inventory-filter-reset = Resetuj

## The avatar picker floater (viewer-inventory-share-picker).

avatar-picker-title = Wybierz rezydenta
avatar-picker-tab-search = Szukaj
avatar-picker-tab-friends = Znajomi
avatar-picker-tab-near-me = W pobliżu
avatar-picker-go = Szukaj
avatar-picker-ok = OK
avatar-picker-cancel = Anuluj
## The item properties floater + Open previews
## (viewer-inventory-open-and-properties).

item-properties-title = Właściwości przedmiotu
item-properties-name = Nazwa:
item-properties-description = Opis:
item-properties-creator = Twórca:
item-properties-owner = Właściciel:
item-properties-acquired = Uzyskano:
item-properties-you-can = Możesz:
item-properties-modify = Modyfikować
item-properties-copy = Kopiować
item-properties-transfer = Przekazać
item-properties-group = Grupa:
item-properties-share = Udostępnij
item-properties-anyone = Wszyscy:
item-properties-next-owner = Następny właściciel:
item-properties-for-sale = Na sprzedaż
item-properties-sale-original = Oryginał
item-properties-sale-copy = Kopia
item-properties-sale-contents = Zawartość
landmark-teleport = Teleportuj
animation-play-inworld = Odtwórz w świecie
animation-stop = Zatrzymaj

## The notecard viewer & editor floater (viewer-notecard-editor).

notecard-save = Zapisz
notecard-readonly-note = Nie masz uprawnień do modyfikacji tej notatki.
notecard-status-loading = Ładowanie…
notecard-status-saving = Zapisywanie…
notecard-status-saved = Zapisano.
notecard-status-save-failed = Zapis nie powiódł się.
notecard-status-decode-failed = Nie można odczytać tej notatki.
menu-embedded-item = Otwórz
menu-embedded-open = Otwórz
menu-embedded-copy-to-inventory = Kopiuj do szafy

## The LSL script editor floater (viewer-lsl-editor-save-compile).

script-save = Zapisz i skompiluj
script-readonly-note = Nie masz uprawnień do modyfikacji tego skryptu.
script-running = Uruchomiony
script-reset = Resetuj
script-experience = Przygoda: { $name }
script-status-loading = Ładowanie…
script-status-saving = Zapisywanie i kompilowanie…
script-status-saved = Zapisano.
script-status-compile-failed = Kompilacja nie powiodła się.
script-status-save-failed = Zapis nie powiódł się.
script-error-at = Wiersz { $line }, kolumna { $column }: { $message }
script-error-at-line = Wiersz { $line }: { $message }
script-error-nopos = { $message }

## The inventory gallery (viewer-inventory-gallery).

inventory-gallery-title = Galeria ekwipunku

## The minimap floater (minimap.rs).

minimap-floater-title = Minimapa
# Compass labels around the map edge (international letters).
minimap-compass-north = N
minimap-compass-north-east = NE
minimap-compass-east = E
minimap-compass-south-east = SE
minimap-compass-south = S
minimap-compass-south-west = SW
minimap-compass-west = W
minimap-compass-north-west = NW
minimap-tooltip-avatar = { $name } ({ $distance } m)
minimap-tooltip-avatar-far = { $name } (> { $distance } m)
minimap-tooltip-region = Region: { $name }
minimap-tooltip-parcel = Działka: { $name }
minimap-tooltip-owner = Właściciel: { $name }
minimap-tooltip-sale = Na sprzedaż: L$ { $price } ({ $area } m²)
minimap-tooltip-hint-teleport = Kliknij dwukrotnie, aby się teleportować
minimap-tooltip-hint-map = Kliknij dwukrotnie, aby otworzyć mapę świata

## The world-map floater (world_map.rs).

worldmap-floater-title = Mapa świata
worldmap-tooltip-region = Region: { $name }
worldmap-tooltip-region-agents = Awatary: { $count }
worldmap-maturity-general = Kategoria: Ogólna
worldmap-maturity-moderate = Kategoria: Umiarkowana
worldmap-maturity-adult = Kategoria: Dla dorosłych
worldmap-maturity-above-preference = Powyżej wybranej przez ciebie kategorii treści
worldmap-tooltip-agents = Awatary tutaj: { $count }
worldmap-tooltip-telehub = Telehub: { $name }
worldmap-tooltip-infohub = Infohub: { $name }
worldmap-tooltip-land-sale = Na sprzedaż: { $name } — L$ { $price } ({ $area } m²)
worldmap-tooltip-event = Wydarzenie: { $name }
worldmap-location-none = Kliknij mapę, aby wybrać miejsce
worldmap-location-loading = Wczytywanie…
worldmap-location-invalid = Nieprawidłowe miejsce
worldmap-button-find = Znajdź
worldmap-results-none-found = Nic nie znaleziono.
worldmap-button-teleport = Teleportuj
worldmap-button-copy-slurl = Kopiuj SLURL
worldmap-button-show-selection = Pokaż wybór
worldmap-button-clear = Wyczyść
worldmap-friends-none = Znajomi online
worldmap-friends-name = Śledzony znajomy
worldmap-landmarks-none = Moje landmarki
worldmap-landmarks-name = Śledzony landmark
worldmap-layer-people = Ludzie
worldmap-layer-infohubs = Telehuby
worldmap-layer-land-sale = Ziemia na sprzedaż
worldmap-layer-events = Wydarzenia
worldmap-layer-mature-events = Wydarzenia umiarkowane
worldmap-layer-adult-events = Wydarzenia dla dorosłych
worldmap-layer-region-names = Nazwy regionów

# Build tools (the object edit floater).
build-tools-floater-title = Narzędzia budowania
build-tool-move = Przesuń
build-tool-rotate = Obróć
build-tool-stretch = Rozciągnij
build-toggle-snap = Przyciągaj do siatki
build-toggle-local-frame = Osie lokalne
build-toggle-edit-linked = Edytuj połączone części
build-toggle-stretch-both = Rozciągaj obie strony
build-grid-unit-label = Jednostka siatki (m)
build-position-label = Pozycja
build-rotation-label = Obrót
build-size-label = Rozmiar
build-tab-general = Ogólne
build-tab-object = Obiekt
build-tab-features = Cechy
build-tab-texture = Tekstura
build-tab-content = Zawartość
build-tab-placeholder = Jeszcze nie zaimplementowane

# Karta Zawartość + okno Zawartość obiektu (viewer-prim-inventory-editing).
build-content-no-target = Nie wybrano obiektu
build-content-loading = Wczytywanie zawartości…
build-content-unreadable = Nie można odczytać zawartości
build-content-count = { $count ->
    [one] { $count } element
    [few] { $count } elementy
   *[many] { $count } elementów
}
build-content-new-script = Nowy skrypt
build-content-new-script-name = Nowy skrypt
build-content-rename = Zmień nazwę
build-content-remove = Usuń
build-content-refresh = Odśwież
build-content-no-modify = Nie masz uprawnień do modyfikowania zawartości tego obiektu.
build-content-item-no-modify = Tego elementu nie można modyfikować.
build-content-state-adding = …dodawanie
build-content-state-deleting = …usuwanie
build-content-state-refreshing = …odświeżanie
object-contents-floater-title = Zawartość obiektu
object-contents-none = Nic do wyświetlenia
object-contents-copy = Kopiuj do ekwipunku
object-contents-copy-wear = Kopiuj i załóż
object-contents-no-folder = Twój ekwipunek nie jest jeszcze gotowy — spróbuj ponownie za chwilę.
object-contents-wear-note = Skopiowano do ekwipunku; załóż je stamtąd.
build-selection-none = Nic nie zaznaczono
build-selection-count = { $count ->
    [one] { $count } zaznaczony obiekt
    [few] { $count } zaznaczone obiekty
   *[many] { $count } zaznaczonych obiektów
}
build-selection-no-modify = bez modyfikacji

# Build tools parameter tabs (viewer-prim-parameter-editing).
build-info-creator = Twórca
build-info-owner = Właściciel
build-info-you-can = Możesz
build-group-label = Grupa
build-group-none = (brak)
build-deed = Przekaż grupie
build-share-group = Udostępnij grupie
build-next-owner-label = Następny właściciel może
build-anyone-label = Każdy
build-perm-modify = Modyfikować
build-perm-copy = Kopiować
build-perm-transfer = Przekazać
build-perm-move = Przesuwać
build-object-name-label = Nazwa
build-object-desc-label = Opis
build-flag-physical = Fizyczny
build-flag-temporary = Tymczasowy
build-flag-phantom = Fantom
build-type-label = Typ
build-type-box = Sześcian
build-type-cylinder = Walec
build-type-prism = Graniastosłup
build-type-sphere = Kula
build-type-torus = Torus
build-type-tube = Rura
build-type-ring = Pierścień
build-type-sculpt = Rzeźbiony
build-type-mesh = Mesh
build-cut-label = Cięcie ścieżki (P/K)
build-hollow-label = Wydrążenie (%)
build-hole-default = Domyślny
build-hole-circle = Okrąg
build-hole-square = Kwadrat
build-hole-triangle = Trójkąt
build-twist-label = Skręcenie (P/K)
build-taper-label = Zwężenie
build-hole-size-label = Rozmiar otworu
build-shear-label = Ścięcie góry
build-adv-profile-cut-label = Cięcie profilu (P/K)
build-adv-dimple-label = Wgłębienie (P/K)
build-adv-slice-label = Plaster (P/K)
build-taper2-label = Zwężenie profilu
build-radius-offset-label = Promień
build-revolutions-label = Obroty
build-skew-label = Skos
build-material-label = Materiał
build-material-stone = Kamień
build-material-metal = Metal
build-material-glass = Szkło
build-material-wood = Drewno
build-material-flesh = Ciało
build-material-plastic = Plastik
build-material-rubber = Guma
build-material-light = Światło (przestarzałe)
build-feature-flexi = Elastyczna ścieżka
build-flex-softness-label = Miękkość
build-flex-gravity-label = Grawitacja
build-flex-friction-label = Opór
build-flex-wind-label = Wiatr
build-flex-tension-label = Napięcie
build-flex-force-label = Siła (X/Y/Z)
build-feature-light = Światło
build-light-color-label = Kolor (sRGB)
build-light-intensity-label = Intensywność
build-light-radius-label = Promień (m)
build-light-falloff-label = Zanikanie
build-spot-label = Reflektor (FOV/Ognisko/Otoczenie)
build-feature-animesh = Animowany mesh
build-feature-probe = Sonda odbić
build-probe-volume-label = Objętość
build-probe-volume-sphere = Kula
build-probe-volume-box = Prostopadłościan
build-probe-dynamic = Dynamiczna
build-probe-update-label = Odświeżanie sondy
build-probe-update-static = Statyczne
build-probe-update-dynamic = Dynamiczne
build-probe-update-mirror = Lustro (otoczenie)
build-probe-update-dynamic-mirror = Lustro (wszystko)
build-probe-ambiance-label = Otoczenie
build-probe-near-clip-label = Bliskie przycięcie
build-physics-shape-label = Kształt fizyczny
build-physics-shape-none = Brak
build-physics-shape-prim = Prim
build-physics-shape-convex = Otoczka wypukła
build-physics-gravity-label = Grawitacja
build-physics-friction-label = Tarcie
build-physics-density-label = Gęstość (kg/m³)
build-physics-restitution-label = Sprężystość
bottom-toolbar-build = Buduj
