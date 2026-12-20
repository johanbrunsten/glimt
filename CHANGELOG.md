# Ändringslogg

Formatet följer [Keep a Changelog](https://keepachangelog.com/sv/1.1.0/), versioner följer [SemVer](https://semver.org/lang/sv/).

## [Unreleased]

### Tillagt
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
- M3: på Windows kunde programmet krascha när det avslutades medan ett dokument höll på att stängas. Återskapat i tester och mätläge, inte vid vanlig fönsterstängning.

## [0.0.1-m0] - 2026-12-19

### Tillagt
- Första testrelease av byggkedjan (M0). Ingen PDF-visning ännu.
