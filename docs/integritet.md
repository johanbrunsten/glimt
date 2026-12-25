# Integritet

*[In English](privacy.md)*

Gäller från version 0.3. Glimt är gjort för att kunna läsa känsliga dokument.

**Glimt skickar ingenting.** Inga dokument, ingen text, inga filnamn och ingen statistik. Det finns inga konton, ingen molntjänst och ingen automatisk uppdateringskontroll.

## När något kan lämna datorn

Bara när du själv gör något av detta:

- **Öppnar en länk.** Glimt visar hela adressen först och lämnar den sedan till din webbläsare eller ditt mejlprogram.
- **Kopierar text.** Texten hamnar i datorns urklipp, där andra program på datorn kan läsa den. Glimt ber systemet att inte dela den med dina andra enheter, om du inte har slagit på det i inställningarna. Då skickar systemet den: Universellt urklipp på macOS, Microsofts molntjänst på Windows. På Windows kan den finnas kvar i urklippshistoriken (Win+V) på datorn, om du har slagit på den.
- **Skriver ut.** Glimt lämnar sidorna till systemet när du har valt skrivare och bekräftat i systemets dialog. Därefter styr Glimt inte vad som händer: en nätverksskrivare får sidorna över nätet, och systemet, skrivaren eller en skrivarserver kan spara dem en tid. Köerna får namnet "Dokument från Glimt", inte filnamnet. Väljer du i dialogen att spara som PDF eller skicka vidare gör systemet det.

En fil som ligger i en mapp som synkas, till exempel OneDrive eller iCloud, synkas av det programmet. Det kan Glimt inte påverka.

## Vad Glimt sparar

Dokument och deras text sparas aldrig. Det här sparas i små textfiler som går att läsa i en vanlig textredigerare:

| | Windows | macOS |
|---|---|---|
| Det du har valt i inställningarna | `%APPDATA%\Glimt\glimt.conf` | `~/Library/Application Support/Glimt/glimt.conf` |
| Öppna flikar och de åtta senaste filerna (sökvägar), var du var i de 200 senaste filerna, bokmärken och deras namn, fönstrets plats och sidopanelen | `%LOCALAPPDATA%\Glimt\history.conf` | samma fil |

- Den första mappen på Windows kopieras till en server på en del arbetsplatser. Därför står inga dokument där. Den andra stannar på datorn. Version 0.2.1 och äldre hade allt i den första; det flyttas första gången en nyare version startas. Kopior som redan finns på en server eller i en säkerhetskopia tas inte bort av Glimt.
- Läspositioner sparas utan filnamn, med ett kontrolltal av sökvägen. Den som redan känner till en sökväg kan räkna ut om filen har lästs.
- Bokmärken sparas på samma sätt, utan filnamn. **Namn som du själv skriver på ett bokmärke sparas som vanlig text.** Bokmärken skrivs aldrig i PDF-filen. I en bilaga från ett mejlprogram finns de bara tills fliken stängs.
- Senaste filer, läspositioner och återöppning av flikar stängs av var för sig i inställningarna. Det som fanns sparat tas då bort.
- **Rensa historik** i inställningarna tar bort senaste filer, läspositioner och alla bokmärken. Finns det bokmärken frågar Glimt först. Dokument som är öppna då noteras först när de öppnas igen, men flikarna sparas tills du stänger dem. Tidpunkten för rensningen sparas, så att ett annat öppet Glimt-fönster inte skriver tillbaka det gamla.
- **Radera allt:** avsluta Glimt och ta bort mappen eller mapparna.
- macOS sparar själv några uppgifter om systemets dialoger, bland annat den senaste mappen i dialogen Öppna, i `~/Library/Preferences/io.github.johanbrunsten.glimt.plist`.

En bilaga som dras från ett mejlprogram läses direkt till minnet på Windows. På macOS skriver mejlprogrammet den i en privat, tillfällig mapp, som Glimt raderar så snart filen är läst.

## Hur det säkras

- Programmet innehåller ingen kod för nätverk. Varje version kontrolleras automatiskt och stoppas annars.
- **macOS:** Glimt ber dessutom systemet att neka programmet nätet, det första som händer vid start. Det går inte att ångra så länge programmet är igång. Ett undantag finns: datorns egen utskriftstjänst (`/private/var/run/cupsd`), som bara används när du skriver ut.
- **Windows:** har ingen motsvarighet som ett program kan slå på själv. Vill du ha en spärr även där, lägg till en regel i brandväggen (se nedan).
- **Kraschrapporter på Windows:** Glimt avslutar sig självt vid de flesta krascher, så att ingen rapport görs. Några ovanliga slag går inte att fånga. För dem ber Glimt Windows att utelämna den del av minnet där dokument ligger, men mindre rester kan finnas med.
- **Kraschrapporter på macOS** beskriver var i programmet felet uppstod och innehåller normalt inte dokumentets text. De skickas till Apple bara om du har valt det i systemets inställningar.

Datorns växlingsfil och viloläge kan innehålla delar av minnet från alla program. Skydda dem med diskkryptering (BitLocker eller FileVault).

## För organisationer

Kräver administratör.

### Stänga av funktioner

Värdet 0 (falskt) stänger av funktionen. Användaren ser i inställningarna att organisationen har stängt av den, och det som fanns sparat tas bort nästa gång Glimt startar. Andra värden ändrar ingenting: en låsning kan bara göra Glimt striktare. Kan ett värde inte läsas räknas funktionen som avstängd.

| Namn | Stänger av |
|---|---|
| `ShareCopiedText` | delning av kopierad text med andra enheter |
| `RecentFiles` | listan över senaste filer |
| `ReadingPositions` | sparade läspositioner |
| `ReopenTabs` | att flikar sparas och öppnas igen |
| `Bookmarks` | att bokmärken sparas (de fungerar tills fliken stängs) |
| `Print` | utskrift (sägs när någon försöker skriva ut) |

**Windows:** DWORD-värden i `HKLM\SOFTWARE\Policies\Glimt`, till exempel:

```powershell
reg add "HKLM\SOFTWARE\Policies\Glimt" /v ShareCopiedText /t REG_DWORD /d 0 /f
```

Delningen är också avstängd om Windows egen princip `AllowCrossDeviceClipboard` är 0.

**macOS:** hanterade inställningar (MDM) för `io.github.johanbrunsten.glimt`, med samma namn och booleska värden.

### Nät och kraschrapporter på Windows

Ändra sökvägen till där `glimt.exe` ligger.

Neka Glimt nätet i Windows brandvägg:

```powershell
New-NetFirewallRule -DisplayName "Glimt: inget nät" -Direction Outbound -Program "C:\Program Files\Glimt\glimt.exe" -Action Block
```

Stäng av alla kraschrapporter för Glimt:

```powershell
reg add "HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications" /v glimt.exe /t REG_DWORD /d 1 /f
```
