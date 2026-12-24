# Roadmap till 0.5

Utkast 2026-12-23. Ordningen kan ändras. Inget här är byggt om det inte står i [ändringsloggen](../CHANGELOG.md).

## Det som alltid gäller

1. **Ingen data lämnar datorn utan att användaren har valt det.** Glimt laddar inte upp dokument, text, filnamn eller användningsdata och gör inget sådant i bakgrunden. Det som kan föra data vidare (kopiera, skriva ut, öppna en länk, spara) sker bara när användaren gör det.
2. **Prestanda och stabilitet först.** Varje version mäts mot den föregående.
3. **Liten storlek.** Mål: zip-filerna växer högst 1 MB från 0.2.0 till 0.5 (då 6,6 MB för macOS och 9,1 MB för Windows).

En funktion som inte klarar punkt 1 byggs inte.

## 0.3 Skydd, inställningsfönster, språk och sökning

### Skydd (byggs först)
- **Delning av kopierad text mellan enheter** är avstängd som förval. Att kopiera och klistra in på samma dator fungerar alltid. Delningen slås på i inställningsfönstret, efter en varning om hur texten överförs på det egna systemet.
- **Organisationen bestämmer över valet.** Har den stängt av delningen i Windows (`AllowCrossDeviceClipboard`) eller låst den för Glimt går den inte att slå på, och fönstret säger varför. Glimts egna låsningar läses från `HKLM\SOFTWARE\Policies\Glimt` på Windows och från hanterade inställningar (MDM) på macOS. En låsning kan bara göra Glimt striktare. Går den inte att läsa är delningen avstängd.
- **Två filer på Windows:** val som tema och språk i `AppData\Roaming`; senaste filer, öppna flikar, läsposition och fönstrets plats i `AppData\Local`. Den gamla filen flyttas över och tas bort.
- **Kraschrapporter på Windows:** be systemet att inte ta med eller skicka programmets minne.
- **macOS:** systemet nekar Glimt nätet, utan att det hindrar att flikar öppnas igen.
- **CI** stoppar en version som innehåller nätverksfunktioner.
- **En sida om integritet:** allt Glimt sparar, var det ligger, hur det raderas och hur `glimt.exe` spärras i Windows brandvägg.

### Inställningsfönster
Öppnas med Cmd+, på macOS och från menyn "…" på Windows (Ctrl+,). Varje val gäller direkt.

- **Allmänt:** språk (systemets, svenska, engelska), öppna flikarna från förra gången, startläge för zoom och sidopanel.
- **Utseende:** tema, sidornas färg, mindre rörelse. Tema och sidfärg finns kvar i menyn, eftersom de byts ofta.
- **Integritet:** delning av kopierad text, visa senaste filer, kom ihåg läsposition, knappen "Rensa historik" och en länk till sidan om integritet.
- **Kommentarer** (0.4): författarnamn, tomt som förval, samt färg och linjetjocklek.
- **Textigenkänning** (0.5, om den byggs): av eller på, och språk.

Organisationen kan även låsa senaste filer, läsposition och återöppning av flikar.

### Språk
- Engelska och svenska, valt efter systemet och möjligt att byta.

### Läsning och sökning
- Sökning som tål stavfel, böjningar och flera ord i valfri ordning. Vanliga regler i Glimts egen kod, ingen AI.
- Sökning i alla öppna flikar.
- Kontextmeny vid högerklick i dokumentet, med det som passar där man klickar: markerad text, en länk eller sidan.
- Bokmärken på sidor, sparade lokalt.
- Utskrift genom systemets egen dialog.

## 0.4 Kommentarer

- Överstrykning och understrykning av text.
- Rektangel, ellips, linje, pil, frihand och textruta.
- Ångra, ändra, ta bort och en lista i sidopanelen.
- Vanliga PDF-kommentarer, så att andra program kan visa dem.
- Sparas bara när användaren sparar, i filen eller som kopia. Författarnamn läggs inte till om användaren inte har angett ett.

## 0.5 Skannade dokument

- Mätverktyg för avstånd och yta i skala.
- Textigenkänning (OCR) med systemets inbyggda funktion, så att skanningar går att söka i och markera. Den tas bara med om den
  - bearbetar allt på datorn och fungerar utan nät,
  - fungerar på vanliga Windows-datorer utan att Glimt måste installeras.

  Provet görs tidigt, före 0.4, så att beskedet kommer i god tid.

## Byggs inte

AI-sökning (varken extern eller lokal), chatt med dokument, molnsynk, användarkonton, telemetri, automatisk uppdateringskontroll, formulär och redigering av PDF-innehåll.

## Regler som behöver ändras först

`CLAUDE.md` undantar i dag annotering, utskrift och OCR, och tillåter bara en inställningsfil på disk. Varje undantag ändras i samma gren som funktionen byggs i, med ett beslut i [`decisions.md`](decisions.md).
