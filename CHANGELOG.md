# Ändringslogg

Formatet följer [Keep a Changelog](https://keepachangelog.com/sv/1.1.0/), versioner följer [SemVer](https://semver.org/lang/sv/).

## [Unreleased]

### Nytt
- Utskrift: Cmd+P på macOS, Ctrl+P på Windows, menyerna eller högerklick på en sida. Systemets egen dialog öppnas, där du väljer skrivare, sidor och papper. Sidorna skrivs ut i sina egna färger även i mörkt läge, förminskas om de är för stora för papperet och vrids om de då får bättre plats.
- Bokmärken: Cmd+D på macOS, Ctrl+D på Windows, eller högerklick på en sida. De visas i sidopanelen, där de kan få egna namn, och som ett märke på sidan och miniatyren. De sparas bara på datorn och ändrar aldrig PDF-filen.
- Högerklick i dokumentet öppnar en meny (på macOS även Ctrl+klick). På markerad text går det att kopiera eller söka efter markeringen, på en länk att öppna den eller kopiera adressen, och på sidan att markera all text, anpassa bredd eller sida och gå till en sida.
- Sökning i alla flikar: välj **Alla flikar** under sökfältet när flera dokument är öppna. Träffarna visas per dokument, och ett klick eller Enter byter till rätt flik och sida. Dokument utan text, till exempel skannade, räknas upp.
- Sökningen visar även liknande träffar: ord i andra former ("ledningar" hittar "ledningen"), felstavade ord, ord utan prickar och ringar, och flera ord i valfri ordning nära varandra. De ligger i en egen grupp efter de exakta träffarna och har en tunn ram på sidan. "Hela ord" stänger av gissningarna.
- Glimt finns på engelska. Språket följer systemet och går att byta i inställningarna. Är systemet inställt på ett annat språk än svenska eller engelska visas engelska.
- Inställningsfönster: Cmd+, på macOS, Ctrl+, eller knappen "…" på Windows. Där väljer du återöppning av flikar, zoom i nya dokument, sidopanelen vid start, utseende, mindre rörelse och vad Glimt sparar.
- Kopierad text kan delas mellan dina egna enheter med samma konto, om du slår på det. Det är avstängt från början, och en varning visas först.
- Knappen "Rensa historik" tar bort senaste filer, läsplatser och bokmärken. Finns det bokmärken frågar Glimt först.
- Organisationer kan stänga av delning av kopierad text, senaste filer, läsplatser, sparade bokmärken, återöppning av flikar och utskrift.

### Ändrat
- Sidopanelens fyra vyer väljs med ikoner. Namnet visas när pekaren är över.
- Flikar som inte är aktiva har en svag ram, så att det syns att de är flikar.
- När alla flikar inte får plats visar en nedåtpil en lista över alla öppna dokument med hela namnen, och raden tonas ut i kanten där det finns fler.
- Vanligt mushjul rullar flikraden när pekaren är över den.

### Skydd för känsliga dokument
- Kopierad text stannar på datorn som förval. Den delas inte längre med dina andra enheter genom Universellt urklipp eller Windows urklippssynk.
- macOS: systemet nekar Glimt nätet så länge programmet är igång. Datorns egen utskriftstjänst är undantagen.
- Skrivarköer och skrivarservrar får namnet "Dokument från Glimt", inte filnamnet.
- Windows: öppna flikar, senaste filer och läspositioner ligger i en mapp som stannar på datorn, även på arbetsplatser där inställningar kopieras till en server. Det som redan finns flyttas vid första starten.
- Windows: de flesta krascher ger ingen kraschrapport, och övriga görs utan den del av minnet där dokument ligger.
- Ny sida: [vad Glimt sparar och hur det skyddas](docs/integritet.md).

## [0.2.1] - 2026-12-23

### Ändrat
- Windows: menyraden är ersatt av knappen "…" till höger om flikarna, och menyerna följer Windows 11.
- Windows: texten i programmet visas med Segoe UI.
- macOS: flikarna och knapparna ligger i fönstrets titelrad. Knappen för sidopanelen ligger ovanför panelen, eller bredvid fönsterknapparna när den är stängd.
- Raden med flikar går ända upp och ut i kanten, utan rundat hörn och mellanrum.
- Windows 11: titelraden, raden med flikar och sidopanelen har samma färg.

### Rättat
- Glimts egen ikon visas i titelraden och aktivitetsfältet på Windows och i Dock på macOS medan programmet är igång.
- Windows: filens egenskaper visar rätt version.

## [0.2.0] - 2026-12-22

### Nytt
- Nytt utseende: flikarna och dokumentet på ett blad, sidopanelen bredvid, och knapparna för sida och zoom svävande över sidan.
- Menyrad: högst upp på skärmen på macOS och högst upp i fönstret på Windows.
- Startvyn visar var du var i det senaste dokumentet och vilken mapp filerna ligger i.
- Knappar för nästa och föregående sida.
- Bilagor kan dras från mejlprogram och släppas i fönstret. De öppnas utan att sparas och har ett gem i fliken.

### Ändrat
- Nya färger: varmt grått och bärnsten i ljust läge, grafit och bärnsten i mörkt.
- Sidopanelens bredd går att dra och är densamma i alla vyer. Miniatyrerna ligger en eller två i bredd.
- Zoom, sidopanelen och byte av sida visas med korta rörelser, om inte systemet är inställt på mindre rörelse.
- Mellanslag och Page Down går exakt en sida med Anpassa sida, annars 90 % av fönstret.
- "Anpassa sida" lämnar plats för de svävande knapparna.

## [0.1.2] - 2026-12-22

### Ändrat
- Programfilen är mindre: cirka 10 % på macOS och 5 % på Windows.
- Skannade dokument med JPEG-bilder eller fax-komprimering visas snabbare och drar mindre ström.

### Rättat
- Listorna i sidopanelen flyttade sig när man klickade på den sista raden.
- Listorna fjädrar inte längre när man skrollar förbi slutet. De stannar där, som dokumentet.

## [0.1.1] - 2026-12-21

### Ändrat
- Mellanslag och Page Down flyttar en hel skärmhöjd, inte 90 %.
- Sidopanelen har en enda knapp. Sök nås via fliken i panelen eller Ctrl/Cmd+F.
- Läsplatser sparas utan filnamn. De som sparats tidigare glöms en gång.
- Listan över senaste filer kan stängas av under **Utseende**.
- Windows-versionen levereras som zip-fil.

### Rättat
- Listan i sidopanelen hoppade upp när man klickade längst ner i den.

## [0.1.0] - 2026-12-20

Första versionen för vardagsbruk.

### Tillagt
- M6: hjälpvy med alla kortkommandon (F1 eller **?**).
- M6: robusthetstest (`scripts/torture.py`) som matar motorn med hela och skadade PDF-filer.
- M6: `--probe-gpu` mäter även ren ritning.
- M5: ljust och mörkt gränssnitt som följer systemet eller väljs själv.
- M5: sidor kan visas normala, inverterade eller i sepia, utan att renderas om. Bilder behåller sina färger när sidan inverteras.
- M5: flikar, läsplats, zoom, fönster och utseende sparas löpande och kommer tillbaka vid nästa start. De senaste filerna visas när inget är öppet.
- M5: efter en krasch under återöppningen frågar Glimt innan flikarna öppnas igen.
- M4: flera dokument i flikar som går att flytta, stänga och byta mellan med tangentbordet.
- M4: sidopanel med miniatyrer, innehållsförteckning och sökning (Ctrl/Cmd+B).
- M4: markera text över rader och sidor, dubbelklick för ord, trippelklick för rad, och kopiera.
- M4: klickbara länkar. Adresser utanför dokumentet visas i sin helhet och öppnas först efter godkännande.
- M4: `--measure-tabs`.
- M3: sökning i hela dokumentet (Ctrl/Cmd+F) med träfflista, träffräknare, markering på sidan och "Hela ord". Träffar visas medan texten fortfarande läses in.
- M3: sökningen hittar ligaturer, avstavade ord och å/ä/ö oavsett hur de är lagrade.
- M3: `--measure-search`, och sökmått i `scripts/bench.py`.
- M2: kontinuerlig scroll genom hela dokumentet, zoom 10–3200 %, "Anpassa bredd" och "Anpassa sida", sidnummer som går att redigera, rullningslister och kortkommandon.
- M2: sidor renderas i rutor på flera trådar. Jobb som inte längre behövs avbryts, och en lågupplöst förhandsbild visas medan tunga sidor blir klara.
- M2: benchmark-svit (`scripts/bench.py`, `--measure-scroll`) och större testkorpus.
- M1: öppna PDF via fildialog (Ctrl/Cmd+O), dra-och-släpp, argument och "Öppna med" på macOS. Första sidan visas anpassad till fönstret.
- M1: lösenordsskyddade filer, och tydliga felmeddelanden för filer som saknas, är tomma, skadade, oläsbara eller inte är PDF.
- M1: `--measure-open` och skript för syntetiska testfiler.
- M0: projektskelett, tomt fönster (egui/wgpu, Metal/DX12 med WARP-reserv), MuPDF statiskt länkat, `--selftest`, CI för Windows x64 och macOS arm64, release-flöde för taggar.

### Rättat
- M6: en skadad eller preparerad JPEG 2000-bild kunde skriva utanför sitt minne och krascha programmet. Felet finns i OpenJPEG 2.5.4, som följer med MuPDF.
- M6: filer som packar upp sig till flera GB ger ett fel i stället för att fylla minnet. MuPDF får använda högst 2 GB.
- M6: en sida som inte är klar efter 30 sekunder avbryts och markeras som felaktig.
- M3: på Windows kunde programmet krascha när det avslutades medan ett dokument höll på att stängas. Återskapat i tester och mätläge, inte vid vanlig fönsterstängning.

## [0.0.1-m0] - 2026-12-19

### Tillagt
- Första testrelease av byggkedjan (M0). Ingen PDF-visning ännu.
