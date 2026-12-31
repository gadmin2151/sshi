# Сборка SSHI

Версия пакетов берётся из `Cargo.toml`. Для выпуска 0.5.4 используется Rust 1.96 и зафиксированный `Cargo.lock`.

## Linux

Локально нужны Rust, компилятор C, OpenSSH и инструменты выбранного формата пакетов. Для GTK-клиента установите Python 3, PyGObject, GTK 3 и терминал.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release --bin sshi
sh packaging/build-deb.sh
```

Docker Buildx собирает три DEB с glibc из Debian 11. Для RPM используются те же исполняемые файлы. На машине сборки RPM нужны `dpkg-deb` и `rpmbuild`.

```sh
docker buildx build --platform linux/amd64 -f packaging/Dockerfile --output type=local,dest=dist .
sh packaging/build-rpm.sh dist/sshi_0.5.4_amd64.deb
sh packaging/build-rpm.sh dist/sshi_0.5.4_arm64.deb
```

На Arch Linux или CachyOS установите `base-devel` и соберите пакет для pacman из готового amd64 DEB под обычным пользователем.

```sh
bash packaging/build-arch.sh dist/sshi_0.5.4_amd64.deb dist
```

## Windows x64

Используйте Rust MSVC, Visual Studio Build Tools и Windows SDK. Выполните команды в PowerShell.

```powershell
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo test --locked --features windows-client --lib --bin sshi-windows
cargo build --locked --release --features windows-client --bin sshi-windows
```

Портативный файл находится в `target/release/sshi-windows.exe`.

## macOS Apple Silicon

На Mac с Xcode Command Line Tools и Rust выполните обе команды.

```sh
cargo test --locked
bash packaging/build-mac.sh
```

Скрипт компилирует SwiftUI-приложение и Rust CLI, создаёт пакет в `dist/` и проверяет локальную подпись приложения. Для установки используется штатный Installer. В выпуске используется ad hoc подпись приложения. Сертификат Developer ID и нотариальное заверение Apple в этой сборке отсутствуют.

## Выпуск

Workflow в `.github/workflows/release.yml` собирает и проверяет пакеты на Linux, Windows и macOS. Публикация запускается для тега версии или коммита в `main`, заголовок которого начинается с `Release SSHI `. По завершении всех платформ GitHub Releases получает пакеты и `SHA256SUMS`. Проверка источников и пакетов выполняется командой `python3 packaging/check-release.py`. В `--dist` передайте каталог только с артефактами этого выпуска.

## Сквозные проверки

Установите локальный relay и укажите готовый amd64 DEB.

```sh
cargo install --locked --version 1.5.0 --debug --features server iroh-relay
tests/run-relay-smoke.sh dist/sshi_0.5.4_amd64.deb
```

Тест запускает отдельные SSH-сервер и relay, создаёт временные идентичности, активирует и отзывает приглашение, проверяет интерактивный вход, код возврата удалённой команды, параллельные сеансы и передачу данных через `-L`, `-R` и `-D`. Все три режима также проверяются через команду `sshi forward`, которую запускает графический клиент.

Для проверки P2P и совместимости укажите пути к исполняемым файлам SSHI 0.5.3 и `iroh-relay`. Подготовьте новый `target/release/sshi` командой сборки из раздела Linux.

```sh
python3 tests/p2p_smoke.py target/release/sshi --legacy /path/to/sshi-0.5.3 --relay-bin /path/to/iroh-relay
```

Тест запускает два узла на одном компьютере. Для пары 0.5.4 он дожидается ответа `direct`, останавливает тестовый relay и проверяет передачу 1 МиБ в каждом направлении через уже открытое соединение. С параметром `--legacy` он также проверяет оба сочетания версий клиента и получателя через relay. Отдельно проверьте связь между устройствами в тех сетях, где будет работать SSHI. Для ручной проверки на клиенте с открытым сеансом используйте [`sshi --transport`](../README.md#проверка-p2p).

Для проверки повторного подключения в `tests/mac_relay_smoke.py` две последовательные команды OpenSSH должны создать один общий туннель. После отзыва доступа следующая команда должна получить отказ. Скрипту нужны `sshi` и `iroh-relay` в `PATH`, локальный OpenSSH и возможность слушать порты на loopback.

Для проверки открытого relay запустите тест вручную. Он выходит в интернет и передаёт публичному узлу временные Endpoint ID. Он использует отдельные настройки, тестовый ответчик на loopback и данные `ping` и `pong`. Рабочая служба и доступ к SSH для этого теста не нужны.

```sh
cargo build --release --locked --bins
target/release/sshi config relays
python3 tests/public_relay.py target/release/sshi --public public-eu
```

Тест проверяет отказ до выдачи доступа, повторное принятие одной ссылки, два обмена через один транспорт и отказ после отзыва. Для других регионов подставьте имя из `config relays`. При доступном UDP данные могут пройти напрямую. В стандартном CI обращения к публичным relay нет.

Команда `cargo test --locked download_inspects_each_source_once` проверяет количество запросов `LSTAT` к тестовому серверу SFTP в памяти. Для одного файла и каталога с 16 файлами достаточно 18 запросов. Тест `download_rejects_links_short_reads_and_existing_targets` проверяет отказ при ссылках, укороченном ответе и занятом имени назначения.

После установки пакета проверьте выбор карточек, форму проброса и переключение языка. Для GTK используйте следующие команды.

```sh
xvfb-run -a /usr/bin/python3 tests/profile_clicks.py /usr/bin/sshi
xvfb-run -a /usr/bin/python3 tests/gtk_forward.py /usr/bin/sshi
xvfb-run -a /usr/bin/python3 tests/gtk_invitation.py /usr/bin/sshi
xvfb-run -a /usr/bin/python3 tests/gtk_profiles.py
xvfb-run -a /usr/bin/python3 tests/gtk_profiles.py --benchmark
```

Тест профилей проверяет выбор карточек после правок и фильтрации. Режим `--benchmark` замеряет обработчики GTK на 500 синтетических профилях. Время включает разбор JSON. Запуск внешнего CLI и отрисовка в замер не входят.

На Apple Silicon выполните `bash desktop/macos/test-clicks.sh` в графическом сеансе.
