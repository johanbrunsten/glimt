# Integritet

Gäller från version 0.3. Glimt är gjort för att kunna läsa känsliga dokument.

**Glimt skickar ingenting.** Inga dokument, ingen text, inga filnamn och ingen statistik. Det finns inga konton, ingen molntjänst och ingen automatisk uppdateringskontroll.

## När något kan lämna datorn

Bara när du själv gör något av detta:

- **Öppnar en länk.** Glimt visar hela adressen först och lämnar den sedan till din webbläsare eller ditt mejlprogram.
- **Kopierar text.** Texten hamnar i datorns urklipp, där andra program på datorn kan läsa den. Glimt ber systemet att inte dela den med dina andra enheter. På Windows kan den finnas kvar i urklippshistoriken (Win+V) på datorn, om du har slagit på den.

En fil som ligger i en mapp som synkas, till exempel OneDrive eller iCloud, synkas av det programmet. Det kan Glimt inte påverka.

## Vad Glimt sparar

Dokument och deras text sparas aldrig. Det här sparas i små textfiler som går att läsa i en vanlig textredigerare:

| | Windows | macOS |
|---|---|---|
| Tema, sidornas färg och om senaste filer visas | `%APPDATA%\Glimt\glimt.conf` | `~/Library/Application Support/Glimt/glimt.conf` |
| Öppna flikar och de åtta senaste filerna (sökvägar), var du var i de 200 senaste filerna, fönstrets plats och sidopanelen | `%LOCALAPPDATA%\Glimt\history.conf` | samma fil |

- Den första mappen på Windows kopieras till en server på en del arbetsplatser. Därför står inga dokument där. Den andra stannar på datorn. Version 0.2.1 och äldre hade allt i den första; det flyttas första gången en nyare version startas. Kopior som redan finns på en server eller i en säkerhetskopia tas inte bort av Glimt.
- Läspositioner sparas utan filnamn, med ett kontrolltal av sökvägen. Den som redan känner till en sökväg kan räkna ut om filen har lästs.
- Listan över senaste filer stängs av i startvyn eller i menyn. Då töms den också.
- **Radera allt:** avsluta Glimt och ta bort mappen eller mapparna.

En bilaga som dras från ett mejlprogram läses direkt till minnet på Windows. På macOS skriver mejlprogrammet den i en privat, tillfällig mapp, som Glimt raderar så snart filen är läst.

## Hur det säkras

- Programmet innehåller ingen kod för nätverk. Varje version kontrolleras automatiskt och stoppas annars.
- **macOS:** Glimt ber dessutom systemet att neka programmet nätet, det första som händer vid start. Det går inte att ångra så länge programmet är igång.
- **Windows:** har ingen motsvarighet som ett program kan slå på själv. Vill du ha en spärr även där, lägg till en regel i brandväggen (se nedan).
- **Kraschrapporter på Windows:** Glimt avslutar sig självt vid de flesta krascher, så att ingen rapport görs. Några ovanliga slag går inte att fånga. För dem ber Glimt Windows att utelämna den del av minnet där dokument ligger, men mindre rester kan finnas med.
- **Kraschrapporter på macOS** beskriver var i programmet felet uppstod och innehåller normalt inte dokumentets text. De skickas till Apple bara om du har valt det i systemets inställningar.

Datorns växlingsfil och viloläge kan innehålla delar av minnet från alla program. Skydda dem med diskkryptering (BitLocker eller FileVault).

## För organisationer

Kräver administratör. Ändra sökvägen till där `glimt.exe` ligger.

Neka Glimt nätet i Windows brandvägg:

```powershell
New-NetFirewallRule -DisplayName "Glimt: inget nät" -Direction Outbound -Program "C:\Program Files\Glimt\glimt.exe" -Action Block
```

Stäng av alla kraschrapporter för Glimt:

```powershell
reg add "HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications" /v glimt.exe /t REG_DWORD /d 1 /f
```
