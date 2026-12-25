# Glimt

En avskalad och snabb PDF-läsare för Windows och macOS, skriven i Rust. Glimt är byggd för stora, textrika PDF-filer: att öppna och söka ska kännas omedelbart.

> **Status: version 0.2.1.** Glimt öppnar flera PDF-filer i flikar och låter dig läsa, söka, markera och kopiera text och följa länkar. Den har ljust och mörkt utseende och öppnar flikarna igen där du slutade läsa. Se [milstolparna](#milstolpar).

Glimt är ett personligt verktyg som delas öppet, **utan supportåtagande**.

Glimt skickar ingenting från datorn. Se [vad som sparas och hur det skyddas](docs/integritet.md).

## Ladda ner

Under [Releases](../../releases):

- **Windows 10/11 (x64):** `glimt-windows-x64.zip`. Packa upp och lägg `glimt.exe` där du vill ha den. Programmet är en enda fil som inte behöver installeras eller adminrättigheter.
- **macOS 12+ (Apple Silicon):** `Glimt-macos-arm64.zip`. Packa upp och flytta `Glimt.app` dit du vill ha den. Intel-Macar stöds inte.

### Filerna är inte signerade

Glimt är inte signerat med något utvecklarcertifikat, så operativsystemet varnar första gången.

- **Windows (SmartScreen):** klicka **Mer info**, sedan **Kör ändå**. Varningen visas även när programmet är uppackat ur zip-filen.
- **macOS (Gatekeeper):** försök öppna appen en gång. Gå sedan till **Systeminställningar → Integritet och säkerhet** och klicka **Öppna ändå**. Du kan också ta bort karantänmarkeringen i Terminal:
  ```sh
  xattr -dr com.apple.quarantine /sökväg/till/Glimt.app
  ```
  Appen är ad hoc-signerad (krävs på Apple Silicon) men inte notariserad.

### Göra Glimt till standardprogram för PDF

- **Windows:** Glimt ändrar aldrig registret och skapar ingen filassociation. Högerklicka på en PDF och välj **Öppna med → Välj en annan app**, sedan **Fler appar → Leta efter en annan app på den här datorn**. Välj `glimt.exe` och kryssa i **Använd alltid den här appen**. Flyttar du `glimt.exe` senare måste du göra om detta.
- **macOS:** markera en PDF i Finder och tryck **Cmd+I**. Under **Öppna med** väljer du Glimt och klickar **Ändra alla…**.

## Kortkommandon

Visas även i Glimt med **F1** eller **Hjälp → Kortkommandon**.

| | macOS | Windows |
|---|---|---|
| Öppna | Cmd+O | Ctrl+O |
| Zooma | Cmd + plus/minus, Cmd+hjul, nyp | Ctrl + plus/minus, Ctrl+hjul |
| Anpassa sida / 100 % / anpassa bredd | Cmd+0 / Cmd+1 / Cmd+2 | Ctrl+0 / Ctrl+1 / Ctrl+2 |
| Nästa / föregående flik | Ctrl+Tab / Ctrl+Skift+Tab, Cmd+Skift+] / Cmd+Skift+[ | Ctrl+Tab / Ctrl+Skift+Tab |
| Stäng fliken | Cmd+W, mittenklick | Ctrl+W, mittenklick |
| Visa / dölj sidopanelen | Cmd+B | Ctrl+B |
| Markera ord / rad / allt | dubbelklick / trippelklick / Cmd+A | dubbelklick / trippelklick / Ctrl+A |
| Kopiera | Cmd+C | Ctrl+C |
| Meny för markerad text, länk eller sida (från 0.3) | högerklick, Ctrl+klick | högerklick |
| Sök / stäng sökningen | Cmd+F / Esc | Ctrl+F / Esc |
| Nästa / föregående träff | Enter / Skift+Enter, Cmd+G / Cmd+Skift+G | Enter / Skift+Enter, F3 / Skift+F3 |
| Gå till sida | Cmd+Option+G | Ctrl+G |
| Lägg till / ta bort bokmärke på sidan (från 0.3) | Cmd+D | Ctrl+D |
| Skriv ut (från 0.3) | Cmd+P | Ctrl+P |
| En sida (Anpassa sida) eller 90 % av fönstret ner / upp | Mellanslag, Page Down / Skift+mellanslag, Page Up | samma |
| Första / sista sidan | Home / End | samma |

## Så matchar sökningen

- Stora och små bokstäver spelar ingen roll. Å, ä och ö är egna bokstäver: "a" hittar inte "å".
- Ligaturer och liknande är lika med sina bokstäver: "ﬁ" är "fi" och "m²" är "m2".
- Bindestreck i radslut är valfria: "avlopps-" + "vatten" hittas både som "avloppsvatten" och "avlopps-vatten".
- Radbrytningar och flera mellanslag räknas som ett mellanslag.
- "Hela ord" utesluter träffar inne i längre ord.

Från version 0.3 visas även **liknande träffar**, i en egen grupp efter de exakta:

- Andra former: "ledningar" hittar "ledningen" och "avloppsledning".
- Felskrivna ord: ett fel i ord med minst sex bokstäver, två i ord med minst tio. Första bokstaven måste stämma, eller ha bytt plats med den andra.
- Utan prickar och ringar: "atgard" hittar "åtgärd". Gäller ord med minst fyra bokstäver.
- Flera ord i valfri ordning, om de står inom ungefär trettio ord från varandra på samma sida.
- Siffror måste alltid stämma: "2023" hittar inte "2024".
- Med "Hela ord" måste orden stå precis som du skriver dem, men ordningen är fri.

Är flera dokument öppna finns valet **Alla flikar** under sökfältet, också det från version 0.3. Listan visar de tre första träffarna i varje dokument och en rad som visar alla. Enter går igenom de exakta träffarna i alla flikar först, och sedan de liknande. Bara öppna dokument genomsöks, och inget sparas.

## Utseende

Under **Visa → Utseende**, eller med halvcirkeln uppe till höger, väljer du gränssnittets färger och hur sidorna visas:

- **Automatiskt:** sidorna inverteras när gränssnittet är mörkt.
- **Normala**, **Inverterade** eller **Sepia** gäller alltid.

Inverterade sidor får mörkt papper och ljus text, men färgerna behåller sin ton och bilder ändras inte. En bild som täcker minst 80 % av sidan räknas som en skannad sida och inverteras.

## Integritet och säkerhet

- Glimt gör **aldrig** några nätverksanrop: ingen telemetri och ingen uppdateringskontroll.
- JavaScript i PDF-filer körs aldrig. MuPDF byggs utan JavaScript-motor. Kommandon för att starta program och inbäddade filer körs inte heller.
- Länkar ut ur dokumentet öppnas först när du har sett hela adressen och godkänt den. Bara `http`, `https` och `mailto` går att öppna, och då i systemets vanliga program.
- Glimt sparar bara en liten inställningsfil, `glimt.conf`. Den ligger i `~/Library/Application Support/Glimt` på macOS och i `%APPDATA%\Glimt` på Windows.
- Bilagor kan dras direkt från ett mejlprogram och släppas i fönstret. De öppnas ur minnet, sparas inte och har ett gem i fliken. På macOS passerar bilagan en privat tillfällig mapp som raderas direkt.
- I filen finns utseende, fönstrets plats, de öppna flikarna och de 8 senaste filerna. Listan över senaste filer stängs av under **Utseende → Visa senaste filer**.
- Sida och zoom sparas för de 200 senast lästa filerna, men utan filnamn. Varje fil känns igen på en kontrollsumma (SHA-256) av sökvägen. Den som redan misstänker en viss fil kan ändå räkna ut summan och se att filen finns med.
- Inget innehåll och inga lösenord sparas. Ta bort filen när Glimt är stängt för att glömma allt.

## Mätvärden

Medianer eller intervall från en MacBook med M1 Pro och 120 Hz-skärm, 2026-12-20, med skripten i repot. Windows är provat på en riktig dator och upplevs lika snabbt, men är inte uppmätt.

| | Mål | Uppmätt |
|---|---|---|
| Kallstart till första bildrutan, programmet nyligen kört | ≤ 300 ms | 166 ms |
| Första sidan, 100 MB-fil | ≤ 150 ms | 33 ms |
| Första sökträff, 1 000 sidor | ≤ 200 ms | 3 ms |
| Scroll och zoom | ≥ 60 fps | 117–120 fps |
| Minne med ett dokument, topp | ca 500 MB | 283–447 MB |
| Programfilens storlek, macOS | < 30 MB | 14 MB |

Sidor med mycket tung vektorgrafik tar längre, cirka 310 ms för testfilen. En förhandsbild visas först.

## Kända begränsningar

- **Ingen OCR.** Skannade dokument visas, men det går inte att söka i dem.
- **Kinesiska, japanska och koreanska tecken** visas som rutor om typsnittet inte är inbäddat i PDF-filen. Glimt skickar inte med CJK-typsnitt, eftersom de skulle nästan tredubbla filstorleken (35 MB i stället för 13 MB).
- **Windows utan grafikkort:** Glimt startar med programvarurendering, men scroll och zoom är då mycket långsamma.
- **Skärmläsarstöd** är begränsat. egui har bara delvis stöd via AccessKit.
- **Tecken med fristående diakriter:** ett "å" som är lagrat som "a" direkt följt av en ring hittas som "å". Ligger ringen någon annanstans i texten, som i vissa äldre filer, hittas ordet inte.
- **Sökträffar över sidbrytningar** hittas inte.
- **Länkar utan `http://`**, till exempel "www.example.com", tolkas som filer och blockeras.
- **Flera Glimt samtidigt på Windows:** varje fil som öppnas från Utforskaren startar ett eget fönster. Bara det första sparar sina flikar och inställningar, men läsplatsen sparas från alla.
- **En fil som redan är öppen** öppnas inte en gång till. Glimt visar dess flik och läser inte om filen.
- **Krascher i PDF-motorn:** fel i Rust-koden fångas, och en trasig sida markeras som felaktig. Ett minnesfel i MuPDF:s C-kod kan däremot inte fångas och avslutar appen. Glimt sparar öppna flikar och läsplats löpande, högst en gång i sekunden. Kraschar Glimt inom tio sekunder efter att flikarna har öppnats igen, frågar den innan den försöker på nytt. Över 30 000 körningar med hela och skadade testfiler gav ett minnesfel, som är rättat. Separat arbetsprocess är ett möjligt framtida steg.
- Inget av följande ingår i version 1: annotering, formulär, redigering, uppläsning eller uppslagsvy.

## Bygga själv

Kräver Rust (stable), en C-kompilator och libclang:

- **macOS:** Xcode Command Line Tools.
- **Windows:** Visual Studio 2022 eller senare med C++-verktyg och LLVM/clang (för bindgen).

```sh
cargo build --release
./target/release/glimt --selftest     # renderar en inbäddad test-PDF
scripts/package-macos.sh              # macOS: dist/Glimt.app + zip
```

Mät kallstart på din egen Mac (stäng tunga appar först):

```sh
scripts/measure-startup-macos.sh dist/Glimt.app 15
```

Mät öppning, scroll, zoom, hopp och minne. Låt fönstret vara synligt och maskinen i fred under tiden:

```sh
scripts/make_corpus.py                # skapar testfiler i bench/corpus/ (ca 250 MB)
scripts/bench.py                      # alla testfiler, och dina egna i bench/local/
scripts/bench.py target/release/glimt min-fil.pdf
```

Leta krascher i PDF-motorn med en mapp full av PDF-filer, hela och slumpmässigt skadade:

```sh
cargo build --release --example torture
scripts/torture.py MAPP --damaged 5
```

Lägg egna filer i `bench/local/`, som git ignorerar. Skriptet behöver bara Python 3. På Windows: `python scripts\bench.py glimt.exe min-fil.pdf`.

### Kommandoradsflaggor

| Flagga | Betydelse |
|---|---|
| `--selftest` | Rendera en inbäddad PDF och kontrollera resultatet |
| `--probe-gpu` | Mät wgpu-initiering utan fönster |
| `--exit-after-first-frame` | Avsluta efter första bildrutan (mätning) |
| `--measure-open N FIL` | Öppna filen N gånger i samma fönster och skriv ut tiden till första sidan |
| `--measure-scroll FIL` | Scrolla, zooma och hoppa automatiskt och skriv ut bildfrekvens och väntetider |
| `--measure-tabs FIL FIL …` | Byt flik 30 gånger under textinläsningen och 30 gånger efter, skriv ut tiderna |
| `--measure-search TEXT FIL` | Mät textindex, första träff och sökning, utan fönster |
| `--software` | Tvinga programvarurendering (WARP på Windows) |

På Windows skriver `glimt.exe` bara text om utdata omdirigeras, till exempel `glimt.exe --selftest > ut.txt`.

## Milstolpar

M0 skelett och CI · M1 öppna och rendera · M2 läsmotor · M3 sökning · M4 flikar, sidopanel och markering · M5 teman och tillstånd · M6 härdning och release 0.1.0. Designbeslut loggas i [`docs/decisions.md`](docs/decisions.md).

## Licens

[GNU AGPL-3.0-or-later](LICENSE), eftersom Glimt bygger på [MuPDF](https://mupdf.com) (AGPL). Typsnittet [Inter](https://rsms.me/inter/) är licensierat under SIL Open Font License 1.1 ([`assets/fonts/Inter-LICENSE.txt`](assets/fonts/Inter-LICENSE.txt)).
