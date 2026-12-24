# Glimt – projektregler

Snabb, stabil PDF-läsare i Rust för Windows 10/11 x64 och macOS 12+ arm64. Personligt verktyg, öppet på GitHub, AGPL-3.0-or-later.

## Stack
- Rust stable, workspace: `crates/glimt-core` (motor-trait, MuPDF, textindex och sök) och `crates/glimt-app` (eframe/egui + wgpu, binären `glimt`).
- MuPDF via `mupdf`-craten, statiskt länkad, endast `base14-fonts` (inga CJK/Noto, ingen JS/HTML/EPUB/OCR). Allt bakom `PdfEngine`/`PdfDocument` i `glimt-core/src/engine.rs`.
- `vendor/mupdf-sys` är den publicerade craten plus `vendor/mupdf-sys.patch` (D-021). Ändra aldrig bara det ena; `scripts/check-vendor.sh` jämför och körs i CI. Efter ändring i C-koden: `cargo clean -p mupdf-sys`, annars byggs den inte om.
- Allt `unsafe` mot MuPDF ligger i `glimt-core/src/mupdf_raw.rs`. Rita aldrig via cratens `Device`: den kan avsluta processen (D-011). `mupdf` är låst till exakt version av samma skäl.
- Trådmodell (D-011): en dokumenttråd tolkar sidor, en pool rastrerar rutor. UI:t skickar varje bildruta en prioriterad önskelista (`DocumentWorker::want`).
- Skannade sidor (D-026, D-027): stora JPEG- och fax-bilder packas upp hela, en i taget (`PreparedPage::shares_picture`, `State::next_job`). MuPDF:s cache räknar även packade bilder, se `store_percent`.
- Avslutning (D-017): `main` får inte återvända medan dokumenttrådar lever; använd `finish_threads`. Det gäller även tester.
- Sökning (D-015): matchningsreglerna finns i `glimt-core/src/index.rs`, och de för liknande träffar i `similar.rs` (D-036). Exakta träffar kommer alltid först. Indexering väntar medan sidor renderas, om ingen söker. Teckenpositioner hämtas per sida vid behov och lagras aldrig för hela dokumentet. Alla flikar (D-037): varje dokument söker själv, `search_all.rs` slår ihop listan och `GlimtApp::sync_search` ger alla samma sökord. Ett dokument i bakgrunden får aldrig välja träff själv (`Pick::None`).
- Flikar (D-018): bara den aktiva fliken renderar. Övriga behåller en förhandsbild (`Document::suspend`) och textindexeras en i taget när ingen annan renderar (`DocumentWorker::set_background`). Externa adresser går bara via `glimt-app/src/external.rs`.
- Filsläpp (D-029): `drops.rs` är gemensam, Windows mottagare är `windows_drop.rs` och Macs ligger i `macos_open.rs`. En bilaga har ingen sökväg: använd `Document::saved_at`, inte `path`, för allt som ska minnas en fil.
- Mät bara med skärmen på och olåst: i ett dolt fönster släpper egui-wgpu inte texturer, så minnet blir missvisande.
- Kommandon (D-028): namn, kortkommandon och menyer finns bara i `glimt-app/src/commands.rs` och körs av `GlimtApp::run`. Macs menyrad (`MENUS`) görs i `macos_open.rs`. Windows har ingen menyrad utan knappen "…" (`MORE`) och menyer i Windows 11-stil (`GlimtApp::fluent`, `theme::flyout`) samt Segoe UI från systemet (D-031). Högerklick i dokumentet: `context.rs` (D-038). Ikoner i `icons.rs`. De svävande knapparna får aldrig dölja dokumentets slut (`view::ROOM`).
- Översta raden (D-032): på macOS är den titelrad, med systemets egna fönsterknappar. Höjd och plats kommer från `macos_open::top_row` (`TopRow`), aldrig från konstanter. Klickbara saker i raden måste ta emot drag (`Sense::click_and_drag`), annars flyttar de fönstret.
- Inställningar (D-034): valen ligger i `Choices` (`state.rs`) och visas i `settings.rs`. Läs aldrig `choices.share`, `show_recent`, `places` eller `reopen` direkt för att avgöra vad som gäller; använd `State::shares`, `keeps_recent`, `keeps_places`, `keeps_bookmarks` och `reopens`, som tar hänsyn till organisationens låsningar (`policy.rs`).
- Utseende (D-020, D-028): alla färger i `glimt-app/src/theme.rs` (kontrasttest mot WCAG AA), sidlägen i `look.rs`. Sidor ritas alltid via `Look::draw`.
- Rörelse (D-030): egui:s `animation_time` styr allt och är 0 om systemet vill ha mindre rörelse. Zoom via knapp eller tangent går genom `Document::glide_zoom`; anropa `settle` innan något annat flyttar vyn.
- wgpu: bara Metal (macOS) och DX12 (Windows, WARP som reserv). Ingen Vulkan/GL, ingen webview/Electron/Tauri.
- Storlek (D-025): beroenden byggs med `opt-level = "s"` utom undantagen i `Cargo.toml`. Slå inte på eframes `clipboard`; urklipp går via `clipboard.rs`. Typsnitten är delmängder (`scripts/subset-fonts.sh`).
- Allt Objective-C ligger i `glimt-app/src/macos_open.rs`. Alla UI-texter ligger i `glimt-app/src/strings.rs`.
- Bokmärken (D-039): `bookmarks.rs`. Ett per sida, med tidsstämpel, så att flera Glimt kan slås ihop utan förlust (`tidy`). `Document::marks` är bara det som visas; ändra alltid genom `GlimtApp::set_bookmark`.
- Utskrift (D-040): `glimt-core/src/print.rs` ritar sidorna, `glimt-app/src/print.rs` är gemensam, dialogerna ligger i `macos_open.rs` och `windows_print.rs`. Dokumentet hålls öppet av `PagePrinter` även om fliken stängs. Filnamnet får aldrig nå skrivarkön. `scripts/check-print.sh` mäter var sidan hamnar på papperet.
- Språk (D-035): varje text är ett par, `text("svenska", "engelska")`, och väljs när den visas. Spara aldrig en översatt text längre än en dialog. `docs/integritet.md` och `docs/privacy.md` ändras alltid tillsammans.

## Principer
- Prestanda och stabilitet först. UI-tråden blockeras aldrig; tungt arbete körs i bakgrundstrådar.
- Läs aldrig hela dokumentet i förväg. MuPDF:s filström är standard; memory-mapping bara om mätning motiverar det.
- Inga `unwrap`/`expect` i filhanteringsvägen (clippy-varning, `-D warnings` i CI). Sidjobb körs i `catch_unwind`; `panic = "unwind"` i release.
- Inga nätverksanrop, och inget får lämna datorn i bakgrunden (D-033, `docs/integritet.md`). Enda undantaget i spärren på macOS är datorns utskriftstjänst (D-040, godkänt av användaren); utöka det aldrig utan att fråga. `privacy::protect` körs först i `main`; `scripts/check-no-network.sh` stoppar nätverkskod. PDF-JavaScript, launch actions och inbäddade filer körs aldrig.
- Skriv inget till disk utom config-filen (`glimt-app/src/state.rs`, D-019), som på Windows är två: val i `%APPDATA%`, allt som nämner dokument i `%LOCALAPPDATA%` (D-033). eframes persistens är avstängd. Mät- och smoke-lägen rör aldrig användarens fil; använd `GLIMT_CONFIG_DIR` för att testa sparning.
- Undantag (D-029, godkänt av användaren): på macOS skriver mejlprogrammet en släppt bilaga i en privat tillfällig mapp, som raderas så snart filen är läst. På Windows läses bilagor direkt till minnet.
- Fråga innan ett beroende av betydelse läggs till (storlek, licens, byggkomplexitet). Kör `cargo deny check`.
- Varje större val loggas i `docs/decisions.md`.

## Bygg inte (v1)
Annotering, formulär, redigering, signering, OCR, uppläsning, molnsynk, regex-sökning, uppslagsvy, egen titelrad på Windows, filassociation/registerändringar på Windows.

## Kvalitetsgrindar (CI på PR:er, taggar och manuellt, D-016)
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`, release-bygge på båda plattformar, `glimt --selftest`, binärkontroller (statisk CRT/endast system-DLL:er på Windows, `minos 12.0` och endast systembibliotek på macOS), fönster-smoke-test, Apple Events-test (macOS). `scripts/bench.py` jämför med `bench/baseline/` och ger bara varningar; den körs vid taggar och med `gh workflow run CI --ref GREN -f bench=true`.

En push utan PR startar ingen CI. Kör grindarna lokalt före push och öppna PR:en när milstolpen är klar. Dependabots PR:er får bara `cargo deny`: starta full CI manuellt på grenen före sammanslagning.

## Sanning om status
- Påstå aldrig att något fungerar utan att det har körts. Skilj på **byggt**, **testat** och **mätt**.
- Inga prestandapåståenden utan mätning. CI-siffror är bara regressionsindikatorer; riktiga värden mäts på riktig hårdvara.
- Säg uttryckligen vad som inte kunde verifieras (t.ex. Windows lokalt, RDP) och hur det verifieras.

## Arbetssätt
- En gren per milstolpe (`m0-skeleton-ci`, …). Stanna och rapportera efter varje milstolpe.
- Inga force-pushar, inga hemligheter i repot.
- Kortkommandon: macOS Ctrl+Tab / Cmd+Shift+]/[ (flikar), Cmd+G / Cmd+Shift+G (nästa/föregående träff), Cmd+Option+G (gå till sida). Windows: Ctrl+Tab, Ctrl+G (gå till sida), F3/Shift+F3 och Enter/Shift+Enter (träffar).

## Plattformsdetaljer
- Windows: `+crt-static` och `_CL_=/MT` (`.cargo/config.toml`), manifest `asInvoker` + PerMonitorV2 via `glimt.rc`/`embed-resource`.
- macOS: `MACOSX_DEPLOYMENT_TARGET=12.0` (gäller även MuPDF:s C-bygge). Paketering: `scripts/package-macos.sh`, ad hoc-signering med `codesign --force --sign -` (utan `--deep`; en enda körbar fil), zip med `ditto -c -k --keepParent`.
