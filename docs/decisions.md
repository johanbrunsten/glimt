# Beslutslogg

Varje större val: beslut, alternativ, motivering, datum. Nyast sist.

---

## D-001 PDF-motor och bindning: MuPDF via `mupdf` 0.8.0, statiskt länkad (2026-12-19)

**Beslut:** `mupdf` 0.8.0 / `mupdf-sys` 0.8.0, som bygger MuPDF 1.27.2 från källkod och länkar det statiskt. Features: bara `base14-fonts`. Allt annat är avstängt (JS, XPS, SVG, CBZ, bildformat, HTML/EPUB, Tesseract, brotli, docx-utdata, systemtypsnitt via `font-kit`).

**Alternativ:**
- PDFium (BSD) via `pdfium-render`. Avfärdat som förstahandsval. Statiska PDFium-byggen är ovanliga och svåra att producera. Dynamisk länkning bryter kravet på en enda `.exe`, och att packa upp en DLL vid start bryter "skriv inget utanför config-katalogen". Reservplanen är alltså **dyr**: den kräver ett eget statiskt PDFium-bygge (gn/ninja, ~1 h CI-tid per plattform) eller att kravet på en fil släpps. Rendering och textextraktion bör vara jämförbara, men det är inte mätt.
- Egen FFI mot MuPDF. Avfärdat: mer kod att underhålla, och craten har redan `Cookie`, `DisplayList` och textextraktion.

**Motivering:** MuPDF är snabbt, robust mot trasiga filer och bygger från källkod i `cargo build` utan förbyggda binärer. Utan JS-motorn blir attackytan mindre, och kravet att aldrig köra PDF-JavaScript uppfylls redan vid kompilering.

**Licens:** MuPDF:s källhuvuden säger "version 3 of the License, or (at your option) any later version". Glimt är därför **AGPL-3.0-or-later**. Craten deklarerar det föråldrade SPDX-id:t `AGPL-3.0`, vilket `deny.toml` tillåter med kommentar.

**Mätt (lokalt, M1 Pro):** release-binär 12,68 MB utan och 35,05 MB med MuPDF:s medföljande typsnitt (`bundled-fonts`: Droid/Noto/SIL, inklusive CJK). Selftest: öppna 2,5 ms, rendera A6 vid 72 dpi 2,5 ms.

## D-002 Renderingsbackend: eframe/egui på wgpu, Metal + DX12, WARP som reserv (2026-12-19)

**Beslut:** eframe 0.38.1 med wgpu 30, endast backends `METAL` (macOS) och `DX12` (Windows). Adapterval: integrerad GPU före diskret, mjukvaruadapter (WARP, `DeviceType::Cpu`) sist. `--software` tvingar WARP för test. DX12 använder FXC (`d3dcompiler_47.dll`, finns i Windows 10+), inte DXC som kräver medskickad DLL.

**Alternativ:**
- glow/OpenGL. Avfärdat. OpenGL är föråldrat på macOS, och på Windows ger WARP via DX12 samma reservläge utan GL-drivrutiner.
- Vulkan på Windows. Avfärdat. Vulkan-loadern och drivrutinsprobning kostar starttid och storlek, och DX12 finns alltid.
- Egen CPU-renderare (softbuffer/tiny-skia). Avfärdat enligt beslut. WARP räcker.

**Motivering:** starttid och stabilitet. Mätt lokalt med `--probe-gpu`: wgpu-instans, uppräkning och device tar **10–22 ms** på Metal. wgpu är alltså inte flaskhalsen vid start (se D-006). DX12 och WARP mäts i CI. Windows-runnern saknar GPU, så CI-körningen testar faktiskt reservläget.

**Verifierat i CI (windows-2025, ingen GPU):** wgpu räknar upp WARP ("Microsoft Basic Render Driver", Dx12, `Cpu`) och väljer det. Fönstret öppnas och första bildrutan ritas: 318–324 ms i tre körningar, fönster och device klara efter cirka 100 ms. `--probe-gpu` på samma runner: instans 307 ms, uppräkning 414 ms, device 1198 ms (första körningen, kallt). Det är CI-siffror och bara en regressionsindikator.

**Inte verifierat:** RDP-session (verifieras manuellt av användaren). Inte heller fallet där en hårdvaruadapter räknas upp men `request_device` misslyckas. Då gör vi i dag inget nytt försök med WARP. Det bör läggas till om det visar sig förekomma.

## D-003 Windows: statisk CRT även för MuPDF (2026-12-19)

**Problem (bekräftat i källkoden):** `mupdf-sys` bygger MuPDF med MSBuild och `platform/win32/*.vcxproj`. Konfigurationen Release|x64 använder `RuntimeLibrary=MultiThreadedDLL` (`/MD`). Rust med `+crt-static` använder `/MT`. Blandningen ger länkfel eller en dynamisk CRT-beroende.

**Beslut:** `_CL_=/MT` i `.cargo/config.toml` `[env]`. `cl.exe` lägger `_CL_` **efter** projektets egna flaggor, så `/MT` vinner. Dessutom `opt-level = 2` för beroenden i dev-profilen, så att `mupdf-sys` även i dev väljer Release-konfigurationen (Debug-konfigurationen länkar `ucrtd`/`msvcrtd` explicit). CI kontrollerar med `dumpbin /dependents` att inga `vcruntime*`/`ucrtbase`/`api-ms-win-crt-*` finns och att alla DLL:er finns i `System32`.

**Alternativ:** patcha `mupdf-sys` via `[patch.crates-io]` och skriva om `.vcxproj`-filerna. Det blir reservplanen om `_CL_` inte räcker.

**Toolset:** `mupdf-sys` känner bara till VS2022 (`v143`) och faller annars tillbaka på `v142`. CI härleder därför `MUPDF_MSVC_PLATFORM_TOOLSET` från installerad Visual Studio.

**Status: verifierat i CI (2026-12-19, windows-2025, Visual Studio 18 / toolset v145).** `dumpbin /dependents` visar bara system-DLL:er (kernel32, user32, gdi32, dwmapi, ole32, oleaut32, shell32, advapi32, dxgi, setupapi m.fl.) och ingen `vcruntime`, `ucrtbase` eller `api-ms-win-crt-*`. Manifestet (`asInvoker`, PerMonitorV2) är inbäddat. `glimt.exe` är 17,4 MB.

**Fallgrop:** i Git Bash på Windows-runnern skymmer `/usr/bin/link` (coreutils) MSVC:s `link.exe`. CI sätter därför `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER` explicit.

**Notering:** MuPDF:s MSBuild-projekt kompilerar med `/GL`, så länkaren byter till `/LTCG` med en varning. Det är ofarligt, men varningen syns i byggloggen.

## D-004 macOS: "Öppna med" via Apple Events (2026-12-19)

**Fynd:** winit 0.30.13 sätter en egen app-delegat i `EventLoop::new()` och implementerar inte `application:openURLs:`. eframe exponerar det inte heller. Filer från Finder, "Öppna med" och Dock-släpp skulle alltså tappas.

**Beslut:** Glimt skapar winit-event-loopen själv och startar eframe med `eframe::create_native`. Mellan `EventLoop::new()` och `run_app` läggs metoden till på winits delegatklass med `class_addMethod`. Delegaten byts inte ut, så winits livscykel förblir orörd. Sökvägarna köas, och UI:t väcks via `egui::Context::request_repaint`. All Objective-C ligger i `macos_open.rs`.

**Testat lokalt:** kallstart via `open -a Glimt.app fil.pdf`. Händelsen kom **före** fönstret, och sökvägen med mellanslag och å/ä/ö kom fram korrekt (`scripts/smoke-macos-open.sh`, körs även i CI).

**Inte testat:** dubbelklick i Finder och släpp på Dock-ikonen. De går via samma Apple Event men bör kontrolleras manuellt. Detsamma gäller en fil som öppnas när appen redan körs.

## D-005 Trådsäkerhet i `mupdf` (2026-12-19, kompileringstest i M0)

**Fakta (låsta i `crates/glimt-core/tests/thread_safety.rs`, som slutar kompilera om de ändras):**

| Typ | Send | Sync |
|---|---|---|
| `Document`, `Page`, `Pixmap`, `Cookie`, `TextPage` | nej | nej |
| `DisplayList` | **ja** | **ja** |

`mupdf` klonar en `fz_context` per tråd (thread-local) från en låst baskontext. `Cookie` finns och kan avbryta rendering och körning mitt i en sida.

**Följd:** båda modellerna är möjliga.
- (a) Varje arbetstråd har en egen dokumentinstans.
- (b) En dokumenttråd bygger `DisplayList`, och arbetstråden rastrerar den parallellt.

`PdfEngine` kräver därför inte `Send`. Valet görs i trådmodellspiken i början av **M2**.

**Notera:** `Pixmap` är inte `Send`, så rastret måste kopieras till en egen buffert (som `RgbaImage`) innan det skickas till UI-tråden. Det sker redan nu.

## D-006 Kallstart: mätning och åtgärdsplan (2026-12-19)

**Mätt lokalt** (M1 Pro, macOS 27.2, release, via `open -a`). **Maskinen var belastad** (load average 6–15, med flera andra appar igång), så siffrorna spretar mycket:

| Fas (ms sedan `main`) | Spann |
|---|---|
| NSApplication + winit event loop | 58–250 |
| fönster + wgpu-instans + adapteruppräkning | +90–430 |
| wgpu device | +4–7 |
| första bildrutan | +45–120 |
| **totalt till första bildruta** | **290–770** |

Direktkörning av binären i ett lugnare läge gav 169–202 ms (5 körningar). wgpu ensamt (`--probe-gpu`) tog 10–22 ms.

**Slutsats:** wgpu-initieringen är långt under 300 ms. Den dominerande kostnaden är AppKit och winit (NSApplication och fönsterskapande) och varierar med systemlasten. Målet ≤ 300 ms står kvar. Riktiga värden mäts av användaren med `scripts/measure-startup-macos.sh` på en ledig maskin.

**Om målet missas:** (1) skapa fönstret dolt och visa det först när första bildrutan är klar, så att användaren aldrig ser en tom ruta, (2) skjuta upp fontladdning (Inter-atlas) och annan init till efter första bildrutan, (3) profilera NSApplication-starten med Instruments.

## D-007 Typsnitt i UI: Inter Regular + Medium (2026-12-19)

Inter 4.1 (OFL-1.1), statiska TTF-filer, två vikter (~830 kB totalt). Ingen variabel font, eftersom den är större och egui inte behöver den. Kan delmängdas till latin för att spara cirka 500 kB om storleken blir ett problem.

## D-008 En dokumenttråd per öppen fil (2026-12-19)

**Beslut:** varje dokument öppnas, renderas och stängs på en egen bakgrundstråd (`glimt-core/src/worker.rs`). UI:t skickar kommandon och läser händelser via kanaler och väntar aldrig. Nya renderingsönskemål ersätter sådana som inte hunnit börja. Varje motoranrop körs i `catch_unwind`. Trådens stack är 8 MB, eftersom MuPDF rekurserar i C på djupt nästlade objekt.

**Alternativ:** en gemensam arbetstråd (en tung fil blockerar då nästa) eller en trådpool direkt. Poolen, avbrytbara jobb och valet mellan modellerna i D-005 hör till spiken i M2. Gränssnittet mot UI:t (kommandon in, händelser ut) är tänkt att överleva det valet.

**Följder för beteendet:** det öppna dokumentet ligger kvar på skärmen tills det nya är klart att visas. Misslyckas öppningen, eller avbryts lösenordsrutan, ligger det kvar.

**Begränsning i M1:** kommer flera filer samtidigt öppnas bara den första. Resten loggas till stderr tills flikarna finns (M4).

## D-009 Fildialog: `rfd` 0.18 (2026-12-19, godkänt av användaren)

**Beslut:** `rfd` (MIT) utan standardfunktioner (de gäller bara Linux). Den tillför två crates: `rfd` och `objc2-uniform-type-identifiers`.

**Alternativ:** egen kod mot NSOpenPanel och IFileOpenDialog. Avfärdat: mer `unsafe`, och Windows-delen går bara att testa i CI.

**Användning:** dialogen skapas på huvudtråden (krav på macOS) och resultatet inväntas på en egen tråd, så UI:t fortsätter rita.

## D-010 Tid till första sidan (2026-12-19)

**Definition:** från att UI:t får sökvägen tills bildrutan med sidans textur har skickats till GPU:n, med appen redan igång. Mäts med `--measure-open N`. Upplösningen är en bildruta, eftersom visningen väntar på skärmens uppdatering (16,7 ms vid 60 Hz).

**Mätt lokalt** (M1 Pro, release, fönster 1100×800 i 2x, load average cirka 4). "Utan cache" är fem nyskrivna kopior (`F_NOCACHE`), var och en öppnad en gång i en ny process. "Upprepat" är medianen i samma process, där filen ligger i diskcachen.

| Fil | Utan cache | Upprepat | Mål |
|---|---|---|---|
| 100 MB, 200 sidor | 43–46 ms | 16,7 ms | ≤ 150 ms |
| 1000 sidor text, 4 MB | 26–29 ms | 16,7 ms | – |
| 100 MB utan xref (reparerad) | 48–60 ms | 16,9 ms | redovisas separat |

**Förbehåll:** filerna är syntetiska och enkla. Reparationen går fort för att strömmarnas längder är korrekta, så att MuPDF kan hoppa över innehållet. En fil med felaktiga längder måste läsas i sin helhet. En tung första sida (kartor, CAD) styrs av renderingstiden och är inte mätt.

**Följd:** MuPDF:s vanliga filström räcker gott. Memory-mapping motiveras inte av siffrorna.

**Minne:** högsta RSS 139 MB efter 1 öppning av 100 MB-filen, 145 MB efter 10 och 147 MB efter 100. Binärstorlek på macOS: 12,96 MB (12,68 MB i M0).
