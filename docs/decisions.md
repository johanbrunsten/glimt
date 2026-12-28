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

*Siffrorna gäller M1, där en enda bild av sidan ritades. Aktuella värden finns i D-013.*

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

## D-011 Trådmodell: en dokumenttråd och en rastreringspool, sidor i rutor (2026-12-19)

**Spik.** Jämförde (a) en dokumentinstans per tråd med (b) en dokumenttråd som bygger `DisplayList` och en pool som rastrerar. M1 Pro, skala 3,5 (A4 = 2082×2947 px), sidor per sekund:

| Fil | (a) 1 tråd | (b) 1 | (a) 4 | (b) 4 | (a) 8 | (b) 8 |
|---|---|---|---|---|---|---|
| text-1000 | 526 | 562 | 295 | 365 | 181 | 175 |
| large-100mb | 387 | 426 | 475 | 426 | 298 | 320 |
| scan | 13 | 13 | 49 | 48 | 83 | 88 |
| vector (40 000 kurvor/sida), totaltid för 20 sidor | 26,0 s | 26,0 s | 7,3 s | 6,9 s | 5,2 s | 4,3 s |

Tolkning av en sida tar 0,1–1,2 ms (33 ms för `vector`), rastrering 1,6–2,1 ms för textsidor, 80 ms för skannade och 1 290 ms för `vector`. Storleken på 1 000 sidor läses på 11 ms.

**Beslut:** (b). Den är lika snabb, men filen öppnas, repareras och låses upp en gång i stället för en gång per tråd. En tolkad sida kan återanvändas vid ny zoom. Poolen har högst 4 trådar: lätta sidor blir långsammare av fler (troligen för att trådarna konkurrerar om MuPDF:s glyfcache; orsaken är inte profilerad) och minnet växer.

**Rutor:** sidor delas i rutor om 1024×1024 px. En tung sida fördelas då på alla trådar, avbrott går fort och djup zoom kostar inte mer minne än det som syns. Ett test visar att rutorna tillsammans är pixelidentiska med hela sidan. Nackdel: en skannad sida tar 170 ms i 9 rutor på en tråd mot 80 ms hel.

**Schemaläggning:** UI:t lämnar varje bildruta en prioriterad önskelista: förhandsbilder för synliga sidor, synliga rutor närmast mitten, rutor strax utanför fönstret, förhandsbilder för grannsidor. Jobb som fallit ur listan avbryts via MuPDF:s cookie.

**Fallgrop (bekräftad med test):** `mupdf::Device` anropar vid `drop` `fz_close_device` utanför `fz_try`. Avbryts ett jobb med ett öppet klippområde kastar det anropet, och MuPDF avslutar då hela processen. Glimt ritar därför via egna FFI-anrop i `mupdf_raw.rs` som släpper ytan utan att stänga den. De läser pekaren ur cratens omslagstyper, så `mupdf` är låst till exakt 0.8.0, och tester vaktar antagandet.

## D-012 Minne: 96 MB texturer, 64 MB MuPDF-cache (2026-12-19)

`mupdf` skapar MuPDF:s cache med taket 256 MB och erbjuder inget sätt att ändra det. Efter varje jobb krymps den därför med `fz_shrink_store` till 64 MB. Den kan tillfälligt vara större medan ett jobb pågår.

Texturcachen (LRU) får 96 MB. Det som syns kastas aldrig, även om det skulle gå över. Mätt med `--measure-scroll` på 100 MB-filen: topp för hela appens minnesavtryck 509–550 MB med 160 MB och 434–481 MB med 96 MB, utan mätbar skillnad i scroll eller hopp. Fönstret var 1100×800 punkter i 2x; större fönster är inte mätta.

## D-013 Läsvyn (2026-12-19)

- **Position** lagras som sida och avstånd in på sidan, inte som avstånd från början. Sidstorlekar läses i bakgrunden efter öppning, och när de blir kända flyttas inte texten. Avstånd räknas i `f64`.
- **Zoom:** befintliga rutor sträcks direkt, och nya renderas när zoomen varit stilla i 80 ms.
- **Anpassa bredd/sida** räknas på den aktuella sidan när läget väljs eller fönstret ändras, inte under scroll. Standard är "Anpassa bredd".
- **100 %** är fysisk storlek enligt systemets konvention: 72 punkter per tum på macOS, 96 på Windows.
- **Första visning:** dokumentet visas när första skärmen är skarp, eller efter 100 ms så snart en förhandsbild finns.
- **Tröghet:** på styrplatta kommer den från macOS. Mushjul och tangenter glider mjukt men har ingen egen tröghet.

**Mätt** (M1 Pro, 120 Hz-skärm, release, nätström, `scripts/bench.py` tre gånger; lägsta–högsta):

| Fil | Första sida | Hopp till skarp sida | Snabb scroll | Minne, topp |
|---|---|---|---|---|
| large-100mb | 33 ms | 17–20 ms | 118–119 fps | 444–453 MB |
| large-100mb-no-xref | 33 ms | 17 ms | 118–119 fps | 439–462 MB |
| text-1000 | 35–37 ms | 25 ms | 119 fps | 323–351 MB |
| scan | 66–67 ms | 59–67 ms | 120 fps | 357–362 MB |
| vector | 300–308 ms | 387 ms | 120 fps | 279–283 MB |

Inga bildrutor över 25 ms. CPU per bildruta p99 högst 7,1 ms. För `vector` visas förhandsbilden först, och vid snabb scroll syns en tom sida i 28 % av bildrutorna.

På batteri sjönk bildfrekvensen i vissa körningar till 47–62 fps för samma fil och program, i ett fall med 30 % bildrutor över 25 ms. Det återkom inte på nätström. Strömhantering är den troliga orsaken men är inte bevisad.

## D-014 Programvarurendering på Windows är långsam (2026-12-19)

**Mätt i CI** (windows-2025, 2 kärnor, ingen GPU, WARP, `text-1000`):

| Variant | Scroll | Zoom | Minne, topp |
|---|---|---|---|
| Standard | 1,7 fps | 1,7 fps | 826 MB |
| Sidorna ritas inte | 2,6 fps | 5,7 fps | 306 MB |
| Utan dithering | 1,7 fps | 1,7 fps | 827 MB |
| Utan vsync | 1,7 fps | 1,9 fps | 827 MB |
| En köad bildruta | 1,5 fps | 2,1 fps | 825 MB |
| `MemoryHints::MemoryUsage` | 1,7 fps | 1,9 fps | 483 MB |

**Slutsats:** även ett nästan tomt fönster når bara 5,7 fps. Ingen av inställningarna ändrar farten märkbart. Vad som tar tiden är inte fastställt. Reservläget gör alltså att appen startar och visar rätt innehåll, men på en sådan maskin är den inte behaglig att läsa i.

**Rättelse:** minnesvinsten bekräftades inte. När inställningen hade införts mätte CI 687–887 MB (`text-1000`: 760 MB), alltså inte 483 MB. Minnestaket på cirka 500 MB överskrids därför med programvarurendering, och orsaken är inte fastställd. Inställningen är kvar eftersom inget tyder på att den skadar.

**Beslut:** `MemoryHints::MemoryUsage` på Windows. Effekten med riktig GPU är inte mätt. Farten optimeras inte vidare förrän den är mätt på riktig Windows-hårdvara och i en RDP-session, eftersom CI-maskinen kan vara missvisande. Om reservläget behöver bli snabbt är alternativen en CPU-renderare (avfärdad i D-002) eller att bara rita om det som ändrats.

## D-015 Sökning (2026-12-19)

**Beroende:** `unicode-normalization` 0.1.26 (MIT/Apache-2.0 och Unicode-3.0, drar in `tinyvec`) för NFKC. Godkänt av användaren. Cirka 130 kB i ett litet testprogram.

**Index:** en rad per sida i minnet: texten som den utvanns, och en *vikt* kopia som söks (gemener, NFKC, ett mellanslag per blankföljd). En gles tabell översätter träffens plats tillbaka. Ingen teckenposition lagras för hela dokumentet; den hämtas för sidor nära skärmen när de har träffar. Text utanför sidans yta tas inte med, eftersom en sådan träff inte kan visas.

**Trådar:** dokumenttråden tolkar sidor till indexet när ingen rendering pågår, eller genast om någon söker. En texttråd utvinner och viker. En söktråd söker igenom det som är klart och rapporterar minst var 8:e ms. Ny inmatning ersätter sökningen mellan två sidor.

**Ordning:** sökningen börjar på den sida som visas och fortsätter runt slutet av dokumentet. Första träffen väljs först när alla sidor före den är genomsökta, så att vyn inte hoppar till fel ställe.

**Bindestreck i radslut** utelämnas i den vikta texten, men platsen sparas. Ett bindestreck i sökordet får matcha en sådan plats. "Hela ord" godtar platsen som ordgräns, så "vatten" hittas i "avlopps-/vatten" även med "Hela ord". Mjuka bindestreck hör aldrig till ordet.

**Tak:** 100 000 träffar per sökning. Räknaren visar då "100 000+".

**Markering:** bärnsten med 30 % täckning, 40 % och kant för vald träff. egui kan inte multiplicera färger, så högre täckning bleker texten.

**Diskcache:** behövs inte. Hela indexet byggs om på under en sekund.

**Mätt** (M1 Pro, release, nätström, sökord "avloppsvatten", `--measure-search` och `scripts/bench.py`):

| Fil | Textindex klart | Sidor/s | Indexets minne | Första träff direkt efter öppning | Sökning i hela filen |
|---|---|---|---|---|---|
| text-1000 | 399–431 ms | cirka 2 400 | 7,6 MB | 3 ms | 3,5–3,7 ms (12 482 träffar) |
| text-1000-damaged | 519–568 ms | cirka 1 900 | 7,1 MB | 83–85 ms | 3,3–3,5 ms |
| large-100mb (200 sidor) | 110–118 ms | cirka 1 800 | 1,2 MB | 2 ms | 0,5 ms |
| mixed (300 sidor) | 64–77 ms | cirka 4 300 | 1,0 MB | 1 ms | 0,4–0,5 ms |
| vector (20 sidor, nästan utan text) | 681–690 ms | 29 | – | – | – |

Målen var första träff inom 200 ms och sökning i färdigt index inom 50 ms. Tiderna gäller bakgrundstrådarna; till det kommer upp till en bildruta innan träffen syns. "Textindex klart" är mätt utan fönster. Under läsning tar det längre, eftersom renderingen går före.

Första sidan (28–42 ms för textfilerna) och scroll (119–120 fps) är oförändrade mot M2. Toppminnet för 100 MB-filerna var 457–491 MB. En körning med avstängd skärm gav 784 fps och 765 MB: utan skärmsynk hinner fler bildrutor köas. En annan gav 2 fps för `scan`, vilket inte återkom i tre omkörningar och inte är förklarat.

## D-016 CI körs sällan (2026-12-20)

**Problem:** repot var tillfälligt privat och de ingående Actions-minuterna tog slut. Samma kod kördes vid push, i PR:en och efter sammanslagning, och tre små Dependabot-PR:er gav sex fulla körningar.

**Beslut:** CI körs på PR:er, vid versionstaggar och manuellt. Ändringar i enbart dokumentation startar inget. Dependabots PR:er får bara `cargo deny`. Benchmark körs vid taggar och manuellt med `bench=true`.

**Följder:** `main` körs inte efter en sammanslagning, så PR:en måste vara uppdaterad mot `main` när den slås ihop. Fel på Windows syns först när PR:en öppnas. En PR kan bara återanvända byggcache från sig själv och från `main`; kör `gh workflow run CI --ref main` om cachen har gått ut, annars kan Windows-bygget ta upp till en timme. Repot ska vara publikt, eftersom vanliga GitHub-körare då är gratis.

## D-017 Ordnad avslutning av dokumenttrådar (2026-12-20)

**Problem:** på Windows kraschade processen (0xc0000005) när den avslutades medan ett stängt dokuments trådar fortfarande städade i MuPDF. Trolig mekanism: att återvända från `main` river C-biblioteket (statiskt länkat) medan trådarna använder det. Själva kraschplatsen är inte undersökt i avlusare.

**Beslut:** `DocumentWorker` lämnar sin dokumenttråd till en lista när den stängs. `finish_threads(limit)` väntar in dem. Programmet väntar högst en sekund och avslutar sedan med `std::process::exit`, aldrig genom att återvända från `main`. Tester som använder en `DocumentWorker` väntar in trådarna på samma sätt.

**Mätt** (Windows Server 2025 i CI, debugbygge, 40 körningar vardera):

| Fall | Krascher före | Krascher efter |
|---|---|---|
| Testprogrammet `search` | 30 | 0 |
| `--measure-search` | 35 | 0 |
| Testprogrammet `open` | 0 | 0 |
| Fönstret stängs efter första bildrutan, 1 000 sidor | 0 | 0 |

## D-018 Flikar, länkar och bakgrundsarbete (2026-12-20)

**Val**
- Filer öppnas en i taget i en kö. En fil som redan är öppen visas i sin flik i stället för att öppnas igen.
- Bara den aktiva fliken renderar. När en flik lämnas behålls en förhandsbild av de synliga sidorna och övriga texturer släpps.
- Dokument i bakgrunden textindexeras en sida i taget sammanlagt, och bara när inget dokument i förgrunden renderar. Utan den regeln tog ett byte till skarp sida i median 58–65 ms med 3 flikar och 189–229 ms med 10 medan texten lästes in. Med den tar det 19–23 ms, lika mycket som när inläsningen är klar (M1 Pro, `text-1000`).
- Länkar ut ur dokumentet går genom en egen typ, `external::Address`, som bara går att skapa för `http`, `https` och `mailto`. Den öppnas av systemet efter godkännande. Allt annat visas som blockerat.

**Känt förhållande**
- Kan ett fönster inte ritas (skärmen av eller låst) hoppar egui-wgpu 0.38.1 ur bildrutan innan texturer släpps (`winit.rs`). Minnet växer då för varje flikbyte, 17 MB i mätningen, och upp till 10 GB efter 600 byten. Byten sker i praktiken bara när fönstret syns, så vi bygger inte runt det. När bildrutorna ritas klart planar minnet ut: 320–580 MB under 600 byten, mätt med en skärmbild per bildruta.
- Första minnesmätningen med synligt fönster gav 217 MB med 3 flikar och 296 MB med 10, före regeln om bakgrundsindexering.
- Innehållsförteckningar med 1 000 och 10 000 rubriker lästes på 3,8 och 19,5 ms.

## D-019 Sparat tillstånd (2026-12-20)

**Val**
- En textfil, `glimt.conf`, med en inställning per rad. Eget format i stället för `serde` med ett filformat: cirka 100 rader kod och inga nya beroenden. Rader som inte går att tolka hoppas över.
- En egen tråd skriver, högst en gång i sekunden, till en temporär fil som sedan byter namn. Vid avslut väntar programmet högst två sekunder på den sista skrivningen.
- En fils läsplats gäller bara om sökväg, storlek och ändringstid stämmer. Dokumenttråden hämtar uppgifterna, så att en långsam nätverksdisk inte stoppar gränssnittet.
- Den aktiva fliken öppnas först. Övriga öppnas i bakgrunden och renderas när de visas.
- **Skydd mot kraschslinga:** medan flikar återöppnas, och tio sekunder efter, finns raden `restoring` i filen. Finns den vid start öppnas flikarna inte av sig själva. Utan det kunde en fil som kraschar MuPDF göra att Glimt aldrig gick att starta.
- Windows startar en process per öppnad fil. Den första äger flikar och inställningar (namngiven mutex), och alla slår samman sina filposter med det som finns på disk.

**Alternativ:** `directories` för sökvägen. Två miljövariabler räcker.

**Verifierat:** process dödad med `kill -9`, flikarna kom tillbaka. Dödad igen direkt efter start, flikarna hölls inne. Att läsa filen tar 0,1–0,2 ms vid start.

## D-020 Teman och sidlägen (2026-12-20)

**Val**
- Samma texturer i alla lägen. Sepia är en färgton i egui:s vanliga ritning. Invertering görs av en egen shader i egui:s ritpass.
- Färgen c blir c + 1 − 2L, där L är luminansen: ljust blir mörkt men skillnaden mellan rött, grönt och blått består. Resultatet läggs mellan `#1B1C1F` och `#E9E8E5`, eftersom rent svart mot vitt är tröttsamt att läsa.
- Bildernas ytor hämtas från MuPDF:s textstruktur, beskurna som på sidan, och ritas ovanpå som de är. Täcker bilderna minst 80 % av sidan, eller är de fler än 500, räknas sidan som skannad och allt inverteras.
- Shadern läser texturer som egui har laddat upp, vilket sker efter bildrutan där de skapas. En ny ruta syns därför en bildruta senare i inverterat läge.
- Accenten är `#E8A33D` i mörkt läge och `#A86200` i ljust, eftersom den ljusa tonen har för låg kontrast mot vitt. Ett test räknar alla par mot WCAG AA (4,5:1 för text, 3:1 för linjer).

**Mätt** (M1 Pro, samma körning, snabb scroll i `text-1000` och `mixed`): M4 118,5 och 117,6 fps, normal 115,8 och 117,5, inverterad 109,4 och 117,3, sepia 116,8 och 118,0.

**Kända brister:** text som ligger ovanpå ett foto behåller sina färger, liksom hela den rektangel bilden upptar. Ett foto som fyller sidan inverteras.

## D-021 Härdning mot skadade filer (2026-12-20)

**Test:** `scripts/torture.py` kör varje fil i en egen process: öppna, innehållsförteckning, länkar, rendering i två storlekar, text och sökning. Underlag: 1 132 PDF-filer ur pdf.js testsvit (hämtade tillfälligt, ligger inte i repot) och 5–12 slumpmässigt skadade versioner av varje.

**Fynd**
1. `bug_jpx.pdf` kraschade i 37 av 60 körningar. AddressSanitizer visar en skrivning utanför heapen i OpenJPEG 2.5.4 (`opj_j2k_read_sod`, rättad uppströms i uclouvain/openjpeg#1621, februari 2026). Ingen publicerad `mupdf-sys` har rättningen.
2. Några små filer använde 2,5–4,3 GB minne.
3. Några sidor blev aldrig klara, och blockerade då resten av dokumentet. Flera av dem gick inte heller att avbryta.

**Val**
- `vendor/mupdf-sys`: craten 0.8.0 oförändrad plus en patch på cirka 150 rader. Den innehåller OpenJPEG-rättningen, ett tak på 2 GB för allt MuPDF allokerar, och att mönster kan avbrytas.
- En sida får tolkas i högst 30 s, och en ruta ritas i högst 30 s (`CancelToken::with_limit`).
- `scripts/check-vendor.sh` hämtar craten, kontrollerar SHA-256 och visar att bara patchen skiljer. Körs i CI.

**Alternativ**
- En gaffel av `mupdf-rs` på GitHub. Kräver ett repo till, och hela MuPDF med undermoduler i varje bygge.
- En bantad kopia. På Windows bygger craten även OCR- och streckkodsdelarna, så bantning riskerar bygget.
- Stänga av JPEG 2000. Många skannade dokument använder det.

**Kostnad:** repot växer med 2 729 filer, 64 MB uppackat och cirka 14 MB komprimerat. Uppgraderingar av `mupdf` kräver att mappen byts. När en version med rättningen släpps bör mappen tas bort, förutsatt att minnestaket löses på annat sätt.

**Resultat:** 0 krascher på 2 × 14 716 körningar (hela och skadade filer, två slumpfrön). Regressionstestet kraschar utan patchen. 9 körningar av 14 716 tog längre än testets 40 s.

**Kvar:** enstaka skadade filer fastnar i MuPDF:s reparation vid öppning, eller i textutdrag, där inget går att avbryta. Gränssnittet fungerar då, men en processorkärna är upptagen tills Glimt stängs. Testet täcker inte Windows.

**Egen process för MuPDF** behövs inte nu. Ta upp frågan igen om krascher syns i praktiken.

## D-022 Mätt mot målen inför 0.1.0 (2026-12-20)

M1 Pro, 120 Hz, nätström, skärmen på, `scripts/bench.py` en gång. Kallstart: 20 starter utan fil och 20 med, `--exit-after-first-frame`.

| Mål | Krav | Uppmätt |
|---|---|---|
| Kallstart | ≤ 300 ms | median 166 ms (156–180), med fil 172 ms (164–213) |
| Första sidan, 100 MB | ≤ 150 ms | 33 ms |
| Första sökträff, 1 000 sidor | ≤ 200 ms | 2,7 ms |
| Sökning i färdigt index | ≤ 50 ms | 3,5 ms |
| Scroll och zoom | 60 fps | 117–120 fps |
| Minne | ca 500 MB | 283–447 MB |

Kallstarten räknas från `main` och med programmet i systemets filcache. Start direkt efter omstart av datorn är inte mätt. De 315–360 ms som mättes i M5 berodde på att datorn var belastad.

`vector` ligger utanför målet för första sidan (314 ms). Filen är gjord för att vara tung och är inte 100 MB-filen som målet gäller.

**Windows (2026-12-20):** användaren har provat CI-bygget på en riktig Windows-dator. Scroll, sökning och övrigt upplevs lika snabbt som på macOS. Det är en bedömning, inga värden är uppmätta. Fjärrskrivbord, datorer utan grafikkort och flera skärmar är inte bekräftade.

**WARP i CI:** `--probe-gpu` fyller en bild på 1920 × 1080 på 5,7 ms. Ritningen förklarar alltså inte de 1–2 fps som D-014 beskriver. Orsaken är troligen hur fönstret visas, men det är inte fastställt.

## D-023 Läsplatser utan filnamn (2026-12-21)

**Önskemål:** det ska inte gå att läsa ut vilka filer användaren har öppnat ur `glimt.conf`.

**Val**
- Varje läsplats nycklas på de första 128 bitarna av en SHA-256 av sökvägen. En andra summa, av sökväg, storlek och ändringstid, avgör om platsen fortfarande gäller.
- Storlek och tid sparas inte heller i klartext. De kunde annars peka ut en fil.
- SHA-256 är skriven i `state.rs`, cirka 50 rader kontrollerade mot FIPS-exemplen, i stället för ett nytt beroende.
- Bara de 8 senaste filerna (startvyn) och de öppna flikarna sparas som sökvägar. Den första listan kan stängas av.
- Gamla `file`-rader läses inte, så tidigare sparade läsplatser glöms en gång.

**Varför inte kryptering:** nyckeln måste ligga på samma dator och läsas utan lösenord, så den skyddar inte mot den som kan läsa filen. Systemets nyckelring skulle ge mer skydd men kräver plattformskod på båda system.

**Begränsning:** den som misstänker en viss sökväg kan räkna ut summan och jämföra. Summan har inget salt, eftersom ett salt skulle ligga i samma fil.

## D-024 Zip-fil för Windows (2026-12-21)

Releasen innehåller `glimt-windows-x64.zip` med `glimt.exe` i stället för exe-filen, på användarens begäran. SmartScreen varnar ändå, eftersom Utforskaren för över märkningen av nedladdade filer till det som packas upp. Bara kodsignering tar bort varningen.

## D-025 Mindre programfil (2026-12-22)

**Mätt**

| | Före (0.1.1) | Efter |
|---|---|---|
| macOS, programfil | 13 757 968 byte | 12 370 240 byte (−10 %) |
| macOS, zip | 7,2 MB | 6,5 MB |
| Windows, programfil | 18 969 088 byte | 17 999 360 byte (−5 %) |
| Windows, zip | 9,4 MB | 9,0 MB |

Hastigheten på macOS (M1 Pro, `text-1000`, två körningar av varje) är oförändrad: 119–120 fps, hopp till skarp sida 33 ms, första sidan 42–44 ms, sökning 3,7 ms. På Windows är hastigheten inte mätt.

**Val**
- **Beroenden optimeras för storlek** (`opt-level = "s"`), utom de som arbetar när sidor ritas, scrollas eller genomsöks. Undantagen står i `Cargo.toml`. Med alla beroenden på `s` blir filen cirka 0,9 MB mindre till, men de tyngsta bildrutorna tog 5,4–6,0 ms i stället för 4,0–4,6 ms.
- **Urklipp utan bildstöd:** eframes `clipboard` drar in avkodare för TIFF, JPEG och PNG. Glimt använder i stället `arboard` direkt, bara för text. Det är samma crate som tidigare, så inget nytt beroende tillkommer. `clipboard.rs` byter ut det egui klistrar in mot systemets text, via `raw_input_hook` och `output_hook`.
- **Delmängd av Inter** (`scripts/subset-fonts.sh`): latin, grekiska, kyrilliska och alla symboler är kvar. Borttaget är främst Inters privata teckenområde, fonetiska tecken och alternativa teckenformer. Ett test kontrollerar att alla tecken i gränssnittet finns, även Mac-tangenterna ⌘ ⌥ ⌃.

**Förkastat:** att ta bort MuPDF:s asiatiska teckentabeller (0,9 MB) eller CMYK-profilen (0,2 MB). Båda behövs för att vissa PDF-filer ska visas rätt.

`scripts/smoke-clipboard.sh` kopierar och klistrar in mot systemet i båda riktningarna och körs i CI på båda plattformarna.

## D-026 Skannade sidor packas upp en gång (2026-12-22)

**Problem:** MuPDF packar upp en bild på nytt för varje ruta som ritas. En JPEG måste läsas från början oavsett vilken del som behövs, så en skannad A4-sida packades upp nio gånger.

**Val**
- Stora JPEG-bilder (1–40 MB uppackade) packas upp hela och ligger kvar i MuPDF:s cache för sidans övriga rutor. Det styrs med `fz_tune_image_decode`. Bilderna hittas när sidan tolkas.
- En bild packas upp i taget. Övriga trådar tar förhandsbilder och andra sidor under tiden (`State::next_job`). En uppackning kan inte avbrytas, så en som ingen längre väntar på blockerar inte nästa.
- Cachens tak (64 MB, D-012) räknar även de packade bilderna för sidor i minnet, och de går inte att kasta. Med 4 MB per sida kastades därför den uppackade bilden direkt. Taket höjs nu efter behov, till högst 128 MB.

**Mätt** (M1 Pro, `--measure-scroll`, två konstgjorda JPEG-skanningar i 300 dpi med 20 sidor; två körningar av varje):

| | Före | Efter |
|---|---|---|
| Hopp till skarp sida, 4 MB per sida | 233 ms | 150 ms |
| Hopp till skarp sida, 1,7 MB per sida | 192 ms | 125 ms |
| Tom sida vid snabb scroll | 7–15 % | 0–1 % |
| Processortid för hela mätningen | 42–47 s | 14–17 s |
| Minne, topp | 350–378 MB | 433–460 MB |

Första sidan tar lika lång tid som förut, inom mätfelet. Övriga testfiler är oförändrade.

**Förkastat**
- Samma sak för förlustfria bilder (Flate): hoppen blev långsammare, 66 → 91 ms.
- Två uppackningar samtidigt: jämnare när två sidor syns, men 506–518 MB minne.

**Inte gjort:** JPEG 2000 och JBIG2 ritas som förut. Riktiga JPEG-skanningar är inte mätta.

## D-027 Fax-komprimerade ritningar (2026-12-22)

**Underlag:** 58 skannade ritningar från användaren, alla CCITT grupp 4 på en sida, oftast cirka 11 000 × 7 500 bildpunkter. Filerna finns bara lokalt.

**Val**
- Samma metod som för JPEG (D-026), med ett undantag: tills den första vyn är skarp ritas rutorna var för sig som förut (`DocumentWorker::first_view_done`). Överst på sidan behöver bara en liten del av bilden läsas, och utan undantaget öppnades mindre ritningar cirka 25 ms långsammare.
- Uppackningen är ett eget steg, `PreparedPage::unpack`, som ritar en enda bildpunkt av bilden.
- Bilder över 40 MB uppackade ritas som förut. Det gäller de största ritningarna i hög zoom.

**Mätt** (M1 Pro, 24 av ritningarna i en fil, `--measure-scroll`, två körningar av varje):

| | Före | Efter |
|---|---|---|
| Hopp till skarp sida, median | 79–83 ms | 32–33 ms |
| Hopp till skarp sida, längsta | 158 ms | 142–217 ms |
| Tom sida vid snabb scroll | 46–47 % | 4–5 % |
| Processortid för hela mätningen | 32 s | 16 s |
| Minne, topp | 359–360 MB | 368–379 MB |

Öppning av fyra av originalfilerna är oförändrad inom mätfelet (58–159 ms).

## D-028 Nytt utseende och menyrad (2026-12-22)

**Underlag:** användaren valde bland skisser: layout nära Evernotes PDF-visare, grafit och bärnsten i mörkt läge, varmt grått och bärnsten i ljust.

**Val**
- **Ett blad med flikar och dokument**, sidopanelen bredvid i egen färg. Sida, anpassning och zoom ligger i två svävande grupper över sidornas nedre hörn. Verktygsraden och flikraden är nu en rad.
- **Plats under sista sidan** (`view::ROOM`): de svävande knapparna får aldrig dölja dokumentets slut, eftersom ritningar har sin titelruta där. "Anpassa sida" räknar med samma plats.
- **Panelen är 216 punkter bred för miniatyrer** (en i bredd) och 290 för text. Byte mellan dem ändrar därför dokumentets bredd.
- **En lista över kommandon** (`commands.rs`) ger namn, kortkommandon och menyer. Knappar, kortkommandon och båda menyraderna går genom `GlimtApp::run`.
- **Menyrad på macOS** med `objc2`, som redan används, alltså utan nytt beroende. winits engelska standardmeny är avstängd. Menyn tar kortkommandona före fönstret, så ett tryck ger bara ett kommando. `muda` hade varit alternativet men drar in fler beroenden.
- **Menyrad på Windows** ritas av egui i fönstret. Den nås inte med Alt.
- **Ikonerna ritas som linjer** (`icons.rs`): ingen ikonfont och inga bilder.
- Startvyn visar mapp och sida för senaste filer, men inte dag: tidszonen skulle kräva ett beroende.

**Mätt** (M1 Pro, två körningar av varje, mot 0.1.2): text är oförändrad (119–120 fps, hopp 33 ms, första sidan 42 ms) och starten lika snabb. Programfilen är 83 kB större.

Hopp mellan fax-ritningar med samma fönsterstorlek tog 76–125 ms i stället för 25 ms. Orsaken är att dokumentytan är 26 punkter högre, så att ofta två ritningar syns i stället för en. Med lika stor yta är versionerna lika: 25–33 ms i den mindre ytan och 117–121 ms i den större. Ritningar med en enda sida påverkas inte.

## D-029 Mejlbilagor som släpps i fönstret (2026-12-22)

**Problem:** en bilaga som dras från ett mejlprogram är ingen fil. winit tar bara emot sökvägar, så inget hände.

**Val**
- **Bilagan öppnas ur minnet** (`Input::Memory`, högst 1 GB). Den hamnar inte i Senaste och öppnas inte igen vid nästa start, eftersom det inte finns någon fil att öppna. Två bilagor med samma namn blir två flikar. Ett gem före namnet i fliken visar att den är temporär.
- **Windows:** en egen mottagare (`windows_drop.rs`) ersätter winits, eftersom ett fönster bara kan ha en. Den tar sökvägar (`CF_HDROP`) först, annars namnlista och innehåll (`FileGroupDescriptorW`, `FileContents`) som ström eller minnesblock. Inget skrivs till disk.
- **Innehållet läses på UI-tråden på Windows**, ett undantag från regeln att den aldrig blockeras: avsändaren får ta tillbaka innehållet när `Drop` har svarat.
- **macOS:** Mail och andra program lämnar ett löfte om en fil (`NSFilePromiseReceiver`) och skriver den själva i en mapp som mottagaren anger. Det går inte att göra i minnet. **Användaren har godkänt** en privat tillfällig mapp (0700) som undantag från regeln att inget annat än inställningarna skrivs. Filen läses på en bakgrundstråd och mappen raderas direkt. Efter en krasch städas den vid nästa start.
- **Apple Mail lämnar ingen utlovad fil utan en sökväg i sin egen mapp** (`Mail Downloads`), upptäckt vid prov. Filer i mejlprogrammens tillfälliga mappar räknas därför som bilagor (`drops::is_temporary`): gem, inte i Senaste, öppnas inte igen. Det gäller även när en bilaga öppnas med dubbelklick. Bara Apple Mails mapp är bekräftad; Outlooks kommer från känd dokumentation.
- Tre metoder i winits fönsterdelegat kapslas in. winits egna anropas först, så vanliga filer fungerar som förut.
- **Beroenden:** `windows`, `windows-core` och `block2` är nu direkta, men fanns redan i trädet via wgpu. Inga nya crates.

**Kan inte lösas här:** program som bara lämnar en webbadress, till exempel en del webbmejl. Glimt gör inga nätverksanrop.

**Testat:** på Windows i CI med ett konstgjort mejlprogram (COM-objekt), på macOS med `GLIMT_SMOKE_DROP`. AppKit lämnar bara ut utlovade filer under en riktig dragning med musen, så det steget spelas av ett eget objekt. Riktiga mejlprogram måste provas för hand.

## D-030 Sidopanelens bredd, sidhopp och rörelse (2026-12-22)

**Underlag:** användarens synpunkter efter prov av D-028 på macOS.

- **Sidopanelen är lika bred i alla vyer**, 250 punkter, och kan dras mellan 216 och 420 (högst halva fönstret). Dubbelklick på kanten återställer. Bredden sparas som `panel-width`. Detta ersätter de två bredderna i D-028. Från cirka 304 punkter visas sidorna två i bredd.
- **Bladet ligger lika högt med och utan sidopanel**, så att flikarna bara flyttar sig i sidled.
- **Mellanslag och Page Down går exakt en sida med Anpassa sida.** I alla andra lägen går de 90 % av fönstrets höjd, så att de sista raderna syns kvar (användarens val).
- **Rörelse:** zoom med knapp eller tangent, sidopanelen, valet i den och knapparna för nästa och föregående sida. Nyp och scroll följer fingrarna som förut. Vid zoom beställs skarpa sidor för slutläget direkt, så rörelsen försenar dem inte.
- **Zoomen rör sig som en fjäder utan översväng** och behåller farten när ett nytt steg kommer innan det förra är klart. Den första versionen startade om vid varje klick. Under rörelsen avrundas inga lägen till hela pixlar, och de skarpa rutorna för slutläget visas samtidigt först när rörelsen är klar. Tidigare byttes de in en och en i fel storlek, så att texten hoppade upp till 10 punkter. Bildfrekvensen var inte orsaken: `zoom_steps` i `--measure-scroll` gav cirka 120 bilder/s både före och efter (M1 Pro, en körning var).
- **Ingen rörelse** om systemet är inställt på det ("Minska rörelse" på macOS, animeringseffekter av på Windows). Läses vid start. Styrs av egui:s `animation_time`; testerna sätter den till 0.

## D-031 Windows får en egen meny och Segoe UI (2026-12-22)

**Underlag:** användaren tyckte att menyraden i fönstret (D-028) kändes främmande i Windows och valde bland tre förslag: göra om menyraden, ersätta den med en knapp, eller det och flikar i titelraden.

- **Knappen "…" ersätter menyraden på Windows.** Menyn (`commands::MORE`) har det som saknar egen knapp och det man letar efter i en meny. Övriga kommandon har knapp, flik eller kortkommando. Knappen och Utseende finns på samma plats i startvyn.
- **Menyerna följer Windows 11** (`theme::flyout`, `flyout_items`): 30 punkter höga rader, markering utan kant, avdelare från kant till kant, punkt och bock för val. De ritas av egui och är inte systemets egna. Färgerna från D-028 är kvar.
- **Segoe UI läses från Windows vid start** (`segoeui.ttf`, `seguisb.ttf`) och läggs före Inter, som har de tecken som saknas. Typsnittet får inte följa med programmet. Saknas filerna används Inter.
- **macOS är oförändrat.** `GLIMT_SMOKE_MENU=more` visar Windows-menyn där, men med Inter.
- **Avvaktar:** flikar i titelraden, som kräver en egen titelrad.

**Kontroll:** CI sparar bilder av menyerna från Windows (`pictures-windows`), eftersom Segoe UI bara finns där.

## D-032 Flikarna i titelraden på macOS (2026-12-23)

**Underlag:** användaren tyckte att två rader ovanför dokumentet såg konstigt ut på macOS och godkände en skiss. På Windows räckte det att det rundade hörnet togs bort. Regeln om ingen egen titelrad gäller därför bara Windows nu.

- **Titelraden är systemets, men genomskinlig**, och innehållet går upp under den (`fullSizeContentView`). Fönsterknapparna, skuggan och menyn Fönster är oförändrade. Filnamnet visas inte längre i mitten; det står på fliken och finns kvar i menyn Fönster och Mission Control.
- **En tom `NSToolbar` gör titelraden högre**, så att systemet självt lägger knapparna mitt i raden. Att flytta knapparna för hand hade krävt att de flyttades tillbaka vid varje storleksändring. I helskärm göms verktygsraden, annars täcker den sidorna.
- **Höjden och var knapparna slutar läses från systemet** varje bildruta (`macos_open::top_row`), eftersom de skiljer sig mellan versioner av macOS.
- **Fönstret flyttas med den tomma delen av raden**, även under en dialog. Minst 56 punkter lämnas alltid fria bredvid flikarna. Dubbelklick följer systemets inställning. winits vy svarar nu nej på `mouseDownCanMoveWindow`, annars följer fönstret med när en flik dras.
- **Knappen för sidopanelen ligger ovanför panelen**, i dess högra kant, och bredvid fönsterknapparna när panelen är stängd, som i Förhandsvisning (användarens val efter prov). Den är därför inte markerad när panelen är öppen. Valet mellan Sidor, Innehåll och Sök ligger överst i panelen, under raden. På Windows ligger knappen kvar bland flikarna.
- **Bladet från D-028 har inget rundat hörn och inget mellanrum ovanför** på någon plattform.
- **På Windows har titelraden, raden med flikar och sidopanelen samma färg**, och dokumentet börjar under en tunn linje, som i Windows 11:s egna program. Med en vit rad under den grå titelraden såg övergången avhuggen ut (användarens synpunkt). Färgen sätts med winits `set_title_background_color`, som bara Windows 11 stöder; Windows 10 behåller sin egen titelrad.

**Kontroll:** `GLIMT_SMOKE_MENU=mouse:X,Y` klickar genom AppKit, i CI på knappen för sidopanelen. Att dra fönstret med musen måste provas för hand.

## D-033 Inget lämnar datorn i bakgrunden (2026-12-23)

**Underlag:** användaren arbetar med känsliga dokument. Glimt får inte göra något i bakgrunden som man inte känner till. Att kopiera, och senare skriva ut, ska fungera, men bara när användaren gör det. Beskrivs för användare i [`integritet.md`](integritet.md).

- **macOS nekar processen nätet.** `privacy::protect` anropar `sandbox_init_with_parameters` med en egen profil först i `main`. Filer, länkar, dialoger och Metal påverkas inte. Den fullständiga sandlådan (App Sandbox) valdes bort: den kräver sparade tillstånd för varje fil som ska öppnas igen, och de är knutna till signaturen, som är ny för varje ad hoc-signerad version. Apples namngivna profil `no-network` avslutar processen på macOS 27.2 (provat). Funktionen saknas i Apples publika headerfiler, så ett misslyckande skrivs ut men stoppar inte starten. **Utskrift** kommer att behöva ett undantag för `cupsd`.
- **Windows** har ingen motsvarighet som en process kan slå på för sig själv. Brandväggsregel beskrivs på integritetssidan.
- **Kopierad text stannar på datorn:** `CanUploadToCloudClipboard` = 0 på Windows, `NSPasteboardContentsCurrentHostOnly` på macOS. Ett val för att tillåta delning kommer med inställningsfönstret.
- **Två filer på Windows:** val i `%APPDATA%`, allt om dokument i `%LOCALAPPDATA%` (`state::Files`). Historiken skrivs före valen, så att inget förloras om det första misslyckas. Flytten sker vid start, även om inget ändras. På macOS räcker en fil.
- **Kraschrapporter på Windows:** ett eget filter avslutar processen före Windows Error Reporting. `abort` och skadad heap går förbi filtret; för dem gäller `WerSetFlags(NOHEAP)`, men stackminne kan finnas med. `WerAddExcludedApplication` hade stoppat alla, men skriver i registret, vilket Glimt inte gör. `SetErrorMode` valdes bort eftersom webbläsaren som startas skulle ärva den.
- **Kontroll:** `scripts/check-no-network.sh` söker nätverksbibliotek och funktioner i programmet, frågar systemet om spärren och letar anslutningar under körning. `scripts/check-windows-privacy.sh` provar flytten och krascher (`GLIMT_SMOKE_CRASH`). Att text inte når en iPhone måste provas för hand.

## D-034 Inställningsfönster och organisationens låsningar (2026-12-23)

**Underlag:** användaren ville kunna klistra in på telefonen, men bara som ett eget val med en varning, och att en organisation ska kunna stänga av det.

- **En dialog i fönstret**, som kortkommandona, och inget eget systemfönster: ett till wgpu-fönster kostar minne och ser olika ut på plattformarna. Varje val gäller direkt. Tema, sidfärg och senaste filer finns kvar i menyn.
- **Delning av kopierad text är av från början.** Rutan blir ikryssad först när varningen har godkänts. Varningen beskriver systemets egen överföring, som Glimt varken styr eller ser.
- **Låsningar läses en gång, vid start** (`policy.rs`): `HKLM\SOFTWARE\Policies\Glimt` och hanterade inställningar på macOS. De kan bara stänga av. Ett värde som inte kan läsas räknas som avstängt. `AllowCrossDeviceClipboard` = 0 i Windows stänger också av delningen. Användarens eget val ligger kvar i filen och gäller igen om låsningen tas bort.
- **Val slås ihop ett och ett** när flera Glimt är igång (`Choices::merged`): det som ändrats i det här fönstret vinner, annars gäller filen. Tidigare sparades bara val från det första, och det kunde skriva över ett nyare val med ett äldre. Då hade delning som stängts av i ett fönster kunnat slås på igen av ett annat.
- **Rensa historik** sparar tidpunkten (`cleared`), så att ett annat Glimt inte lägger tillbaka det gamla.
- **Språkvalet** kommer med den engelska översättningen.

**Kontroll:** `scripts/check-policy.sh` sätter riktiga låsningar i CI på båda plattformarna. `scripts/smoke-clipboard.sh` provar på Windows att märkningen försvinner när delning är på och är kvar när `AllowCrossDeviceClipboard` är 0. `GLIMT_SMOKE_PANEL=settings-privacy` visar fönstret, och `GLIMT_SMOKE_LOCK` lägger till låsningar i prov. Att text når en iPhone när delning är på måste provas för hand.

## D-035 Svenska och engelska (2026-12-24)

**Underlag:** språk ingår i 0.3 (`roadmap.md`), och nya funktioner ska få sina texter på båda språken från början.

- **Texterna ligger som par i `strings.rs`** (`Text`), utan översättningsfiler eller nytt beroende. En text utan översättning går inte att kompilera, och språket kan bytas utan omstart.
- **Första språket i systemets lista som Glimt har** gäller, annars engelska. Valet i inställningarna heter "Svenska" och "English" på båda språken, så att man hittar tillbaka. Det sparas bland valen, som inte säger något om dokument.
- **Menyraden på macOS görs om vid byte** (`translate_menu`), med versaler enligt engelsk Mac-standard (`in_menu_bar`).
- **Menyn "Edit" har ett osynligt tecken sist i namnet.** AppKit lägger annars till Writing Tools, AutoFill, diktering och emoji i en meny med exakt det namnet. Glimt har inget att skriva i, och sådana verktyg kan skicka text från datorn.
- **Systemets egna dialoger** (öppna fil, "Om Glimt" på macOS) följer systemets språk, inte valet i Glimt. `CFBundleLocalizations` anger svenska och engelska.
- **Hjälp och fel på kommandoraden är bara på engelska.** De används för mätning och test, och var tidigare blandade.
- Integritetssidan finns på båda språken. README, ändringslogg och beslut är kvar på svenska.

**Kontroll:** `GLIMT_SMOKE_LANGUAGE=sv|en` väljer språk i prov, och `GLIMT_SMOKE_MENU` skriver ut menyraden så som systemet har den. CI kontrollerar den på macOS och sparar bilder av inställningarna på båda språken från Windows.

## D-036 Liknande träffar i sökningen (2026-12-24)

**Underlag:** sökningen ska tåla stavfel, böjningar och flera ord i valfri ordning (`roadmap.md`), med vanliga regler i egen kod och utan AI.

- **Exakta träffar är oförändrade** och kommer alltid först, i räknaren, i listan och med Enter. Liknande träffar är en egen grupp efter dem och har en ram på sidan i stället för en tydlig fyllning, så att skillnaden inte bara är en färgnyans. En liknande träff väljs av sig själv först när hela dokumentet är genomsökt utan exakt träff.
- **Reglerna** (`similar.rs`) använder listor över ändelser på svenska och engelska, ingen ordlista. Ett ord är likt om det skiljer i ändelse, även sist i en sammansättning, i accenter eller i ett par bokstäver. Oregelbundna former ("gå" och "gick") hittas inte.
- **Stavfel kräver sex bokstäver för ett fel och tio för två**, samt rätt första bokstav (eller de två första omkastade). Med ett fel redan i fem bokstäver gav "starta" även "svart" och "fönstret" även "först", i prov på projektets egna dokument.
- **Siffror gissas aldrig.** Ett nästan rätt årtal eller en nästan rätt dimension är fel svar.
- **Flera ord** ska stå inom trettio ord på samma sida. Står de på flera ställen nära varandra väljs det tätaste. Småord som "och" och "av" hoppas över om det finns andra ord.
- **"Hela ord" stänger av gissningarna** men inte den fria ordningen. Ingen ny ruta behövdes.
- **Tak:** 10 000 liknande träffar per sökning.

**Mätt** (M1 Pro, release, text-1000, `--measure-search`, median av 20, med andra program igång): första träffen är i stort sett oförändrad, 3 ms. Sökning i hela filen tar 25–42 ms beroende på sökord, mot 3,8 ms för bara exakta träffar. Sökningen går i en egen tråd och visar träffar efter hand.

## D-037 Sökning i alla flikar (2026-12-24)

**Underlag:** `roadmap.md`. Sökning över flikar var undantaget i v1; undantaget är borttaget ur `CLAUDE.md`.

- **Ett val under sökfältet, Dokumentet eller Alla flikar**, som bara finns när flera dokument är öppna. Valet och sökordet sparas inte på disk.
- **Varje dokument söker för sig**, med samma regler och trådar som förut. `search_all.rs` lägger bara ihop resultaten. En flik som öppnas under tiden genomsöks också. Reglerna för bakgrundsflikar (D-018) gäller: text läses in ur ett dokument i taget och aldrig medan en synlig sida renderas.
- **Träffarna grupperas per dokument i flikarnas ordning**, tre från varje tills läsaren ber om alla. Annars skulle ett stort dokument dölja resten.
- **Exakta träffar kommer först även här:** Enter går igenom de exakta i alla flikar och sedan de liknande. I listan visas de exakta först i varje dokument.
- **Fliken byts aldrig av sig själv**, bara vid klick, Enter eller pilarna. Läsplatsen i övriga flikar ändras inte av en sökning.
- **Dokument utan text räknas upp under antalet.** Annars skulle en skannad ritning se ut att vara genomsökt utan träff.

**Mätt** (M1 Pro, release, tio flikar med 1 000 sidor var, i testmiljön utan fönster, median av 8): 34–49 ms från sökord till att alla flikar är genomsökta. Textinläsningen av alla 10 000 sidor tog 11,5 s och görs en gång, i bakgrunden.

## D-038 Kontextmeny i dokumentet (2026-12-24)

**Underlag:** `roadmap.md`, tillagd på användarens begäran.

- **Innehållet beror på vad som ligger under pekaren:** markerad text, en länk, annars sidan. Ligger en länk i markerad text visas båda. Är något markerat på ett annat ställe finns "Kopiera" även i sidans meny, så att man inte måste träffa texten.
- **Högerklick ändrar aldrig markeringen.** Ett klick utanför menyn stänger bara den, och Esc stänger menyn före sökningen och markeringen. Sidan rullar inte medan menyn är öppen.
- **En länk öppnas på samma sätt som vid klick,** alltså efter frågan med hela adressen. En kopierad adress har inga osynliga tecken (`external::Address`). Kopiering följer valet om delning mellan enheter (D-033, D-034).
- **"Sök efter markeringen"** gäller högst 100 tecken på en sida, eftersom träffar aldrig går över en sidgräns. Annars är raden grå. Avstavning i radslut tas bort.
- **Ctrl+klick på macOS** kommer från systemet som ett vanligt klick och tolkas i `document.rs`.
- Menyn ligger i `context.rs` och använder samma rader och utseende som övriga menyer.

**Kontroll:** `GLIMT_SMOKE_MENU=right:X,Y` högerklickar i prov, och `selected:X,Y` markerar all text först. CI sparar bilder från Windows.

## D-039 Bokmärken (2026-12-24)

**Underlag:** `roadmap.md`. Förslaget med lagring, bilagor och rensning är godkänt av användaren.

- **Högst ett bokmärke per sida.** Då räcker ett kommando för att lägga till och ta bort, och bokmärket behöver bara ett namn om läsaren vill. Ett borttaget namn kommer tillbaka om bokmärket läggs till igen medan fliken är öppen.
- **De sparas bland historiken** (`history.conf` på Windows), aldrig i PDF-filen. Filen anges med samma kontrolltal av sökvägen som läsplatser. Namnen är läsarens egen text och står i klartext, vilket sägs på integritetssidan.
- **Bokmärkena följer sökvägen.** Ändras filen finns de kvar på samma sidnummer. Flyttas filen eller byter den namn hittas de inte, men de kommer tillbaka om filen läggs tillbaka.
- **Varje bokmärke har en tidsstämpel, och ett borttaget finns kvar som borttaget.** På Windows kan varje öppnad fil starta ett eget Glimt. Filen på disk slås ihop bokmärke för bokmärke, så att inget fönster skriver över ett annats. Ett fönster läser om bokmärkena när det öppnar ett dokument och när det sparar.
- **Rensa historik tar bort även bokmärken**, eftersom de visar vad som har lästs. Finns det några frågar Glimt först, för de går inte att återskapa. Ett bokmärke som läggs till efter rensningen sparas, även i ett dokument som redan var öppet.
- **Organisationen kan stänga av att de sparas** (`Bookmarks`). De fungerar då tills fliken stängs, som i bilagor, och panelen säger varför. Något eget val för användaren finns inte: det skulle radera alla bokmärken med ett klick.
- **Tak:** 10 000 bokmärken totalt och 120 tecken per namn.
- **Panelens val visas med ikoner** på användarens begäran, eftersom fyra namn inte får plats. Namnen visas under pekaren och läses av skärmläsare.

**Kontroll:** `GLIMT_SMOKE_PANEL=bookmarks` visar panelen med två bokmärken. `scripts/check-policy.sh` provar låsningen i CI.

## D-040 Utskrift (2026-12-25)

**Underlag:** `roadmap.md`. Förslaget och undantaget i nätskyddet är godkända av användaren. Utskrift var undantagen i v1; undantaget är borttaget ur `CLAUDE.md`.

- **Systemets egen dialog, alltid.** Inget når en skrivare innan läsaren har bekräftat där. macOS: `NSPrintOperation` med en vy som aldrig syns. Windows: `PrintDlgEx` och GDI på en egen tråd. Inget nytt beroende, bara fler delar av `windows`-craten.
- **Glimts egen motor ritar sidorna som bilder**, 600 punkter per tum i gråskala och 300 i färg, avpassat så att skrivarens punkter aldrig delas. Alternativet på macOS var att lämna PDF-filen till systemets PDF-motor. Det ger mindre utskriftsjobb, men då tolkar en andra motor okända filer, och resultatet kan skilja sig från skärmen. Text i en PDF som sparas från dialogen går därför inte att markera.
- **Gråskala väljs per sida efter ett litet prov, men varje bit kontrolleras.** Finns det färg som provet missade skrivs biten i färg.
- **Sidor förminskas men förstoras aldrig**, och de vrids om de då blir större. Sidorna får alltid dokumentets egna färger, oavsett läge på skärmen.
- **Filnamnet lämnas inte ut.** Jobbet heter "Dokument från Glimt", eftersom köer och skrivarservrar visar och kan spara namnet.
- **Undantag i nätskyddet på macOS (D-033):** bara `/private/var/run/cupsd`, som är en fil på datorn. Allt annat är fortfarande spärrat. Skrivare som macOS själv letar upp på nätet kan därför saknas i listan; de läggs till i Systeminställningar. `check-no-network.sh` kontrollerar undantaget och tre grannar.
- **Dokumentet hålls öppet tills utskriften är klar**, även om fliken stängs. Stängs Glimt väntar fönstret och erbjuder att avbryta.
- **En sida som inte går att rita** blir tom eller ofullständig, resten skrivs ut och läsaren får veta vilka det gäller.
- **Organisationen kan stänga av utskrift** (`Print`).

**Mätt** (M1 Pro, release, till PDF-fil, från programstart, en körning): 40 skannade sidor 7 s, 300 blandade sidor 28 s med högst 742 MB minne, 20 sidor mycket tung vektorgrafik 42 s.

**Kontroll:** `scripts/check-print.sh` skriver ut till fil på båda systemen och kontrollerar färg, sidantal och att sidan ligger mitt på papperet. `GLIMT_SMOKE_PRINT=dialog` öppnar dialogen. En riktig skrivare måste provas för hand.

## D-041 Ny appikon (2026-12-28)

**Underlag:** ritad av användaren i Affinity och Icon Composer, efter flera förslag. Kraven var att ikonen inte är mörk, att motivet går ända ut till kanten och att accentfärgen är med.

- **Ett blått ark med nedre högra hörnet uppvikt**, över Glimts accentgula (`#FFE3A3` till `#F0AE4A`). I mörkt läge är arket djupblått.
- **Förlagan är `assets/icon/Glimt.icon`.** macOS 26 visar den direkt, med Liquid Glass och eget mörkt läge. Den måste kompileras med Xcode 27, eftersom Xcode 26 inte läste filen från Icon Composer. CI gör det i ett eget jobb (`scripts/compile-icon.sh`) och lämnar över `Assets.car` till paketeringen. Utan den filen varnar ett lokalt bygge och får den platta ikonen.
- **Windows och macOS 12–15 får `glimt-1024.png`**, som är exporterad från Icon Composer. `scripts/make_icons.py` gör `.ico` och `.icns` av den med Chrome, som bara behövs när ikonen ändras.
- **Högst 24 px har en egen, enklare ritning** på hela pixlar, eftersom vikningen annars blir grumlig.
- **Storleken hålls nere:** `Assets.car` innehåller bara vektorlagren för macOS 26 och senare, och `.icns` slutar vid 512 px. Annars hade appen vuxit med drygt 3 MB, mot högst 1 MB fram till 0.5 enligt `roadmap.md`.
- **Titelraden och aktivitetsfältet på Windows** får 256 px-bilden förminskad av eframe, alltså inte den enklare ritningen.
