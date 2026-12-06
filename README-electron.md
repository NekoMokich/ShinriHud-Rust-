# Shinri Hub / Shinri Trial на Linux

Лаунчер запускается как **нативное Linux-приложение** (Electron), а игровой
модуль `shinri-trial.exe` — через **Proton** в уже существующем префиксе
Garry's Mod (`appid 4000`). Wine/Windows-эмуляция самого лаунчера не нужна.

## Запуск

```bash
cd /home/mokich/Documents/opencode_projects/shinri-ebeska
./run-shinri.sh
```

Скрипт сам поднимает Electron с пропатченным main-процессом.

Требования:

* Steam запущен и выполнен вход;
* Garry's Mod установлен (Windows-версия, запускаемая через Proton);
* установлен Proton (используется `Proton - Experimental`);
* существует префикс `steamapps/compatdata/4000` (он уже есть).

## Что было пропатчено

Оригинальный `index.cjs` рассчитан только на Windows. Читаемая копия
`linux/app/packages/main/dist/index.linux.cjs` содержит Linux-ветки:

| Функция | Было (Windows) | Стало (Linux) |
|---|---|---|
| `Tt()` | `tasklist.exe` / `powershell.exe` | чтение `/proc` (`comm` + `.exe` из `cmdline`) |
| `Dt()` | `Get-CimInstance Win32_Process` | фильтр по `/proc` |
| `rn()` | процессы `steam.exe` + `steamwebhelper.exe` + реестр `ActiveUser` | процессы `steam` / `steamwebhelper`, без реестра |
| `z()` | `reg query HKCU\...\ActiveProcess` | не используется на Linux |
| `en()` | `steam.exe` + `steamapps` | `steamapps` + `steam.sh`/`steamrt64`/`steam` |
| `tn()` | `steam.exe` | `steam` / `steamwebhelper` |
| `watchExternalPid()` | `powershell Wait-Process` | опрос `/proc/<pid>` |
| `Ct()` | VBScript/`.lnk` через `wscript` | ярлык `.desktop` |
| запуск игры | `spawn(shinri-trial.exe)` | `proton run shinri-trial.exe ...` |

Дополнительно:

* пути `ST_GMOD_ROOT`, `ST_CLIENT_DLL`, `ST_GAME_LOG` конвертируются в
  Windows-вид `Z:\...` (Proton монтирует `/` как `Z:`);
* в окружение Proton передаются `STEAM_COMPAT_CLIENT_INSTALL_PATH`,
  `STEAM_COMPAT_DATA_PATH`, `SteamAppId`/`SteamGameId = 4000`;
* иконка трея берётся из `buildResources/icon.png` (`.ico` на Linux не читается);
* отключены перетаскиваемые области Electron: в Linux-сборке `-webkit-app-region: drag`
  на `.hub` раздувалась на всё окно и перехватывала клики (включая кнопки EULA).
  В preload добавлен сброс всех drag-областей и узкая 8-пиксельная полоса сверху
  для перетаскивания окна.

## Файлы

* `run-shinri.sh` — запуск лаунчера.
* `linux/app/` — распакованное приложение `st-hub` с пропатченным main-процессом.
* `linux/runner/` — Electron 45.6.1 для запуска приложения.
* `linux/app/packages/main/dist/index.orig.cjs` — резервная копия оригинала.
* `linux/app/packages/preload/dist/index.cjs` — preload с фиксом drag-областей.
* `linux/app/packages/preload/dist/index.orig.cjs` — резервная копия preload.
* `resources/packfiles/host.shinri.box` — игровой контейнер (симлинк).

## Если игра не стартует

Логи лаунчера и игры:

```bash
~/.config/Shinri Trial/logs/
```

Подробный лог Proton:

```bash
PROTON_LOG=1 ./run-shinri.sh
# затем: ~/steam-4000.log или steam-<pid>.log
```

Если лаунчер пишет, что игра уже запущена, закройте `shinri-trial.exe`
(игру), оставшуюся от предыдущего запуска.

## Если нужно снова увидеть EULA

Удалите ключ `legalConsent` из `~/.config/st-hub/store.json` и перезапустите
лаунчер.
