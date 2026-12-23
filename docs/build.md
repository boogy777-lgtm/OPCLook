# Сборка и выпуск OPCLook

## Windows x64

Понадобятся rustup, компоновщик MSVC и Windows SDK. Rust фиксируется в `rust-toolchain.toml`, ревизии Rune и Ronbb — в `Cargo.toml`, версии зависимостей — в `Cargo.lock`. Выполняйте команды в корне репозитория.

```powershell
rustup target add x86_64-pc-windows-msvc
cargo run --locked -p opclook --bin opclook
./scripts/package-release.ps1 -Configuration release
```

В `target/x86_64-pc-windows-msvc/release/package` появятся `opclook.exe`, `opclook-cli.exe`, сетевой помощник, лицензия и документация. Переменные `OPCLOOK_CHECK_ONLY_SKIP_RESOURCES` и `OPCLOOK_HELPER_TEST_NO_MANIFEST` допустимы только при проверках. В рабочей сборке они должны отсутствовать.

### Комплект с установщиком

Нужны 64-разрядный PowerShell 7 и Inno Setup 6 с русским языковым файлом. Запускайте сценарий на чистой тестовой машине Windows x64. Он устанавливает и удаляет OPCLook в стандартных каталогах. Параметр `-TestAllUsers` добавляет проверку общей установки и требует прав администратора. Без него проверяется только личная установка.

```powershell
./scripts/build-windows-release.ps1 -Destination "$PWD/dist" -TestAllUsers
Get-FileHash ./dist/*.exe, ./dist/*.zip -Algorithm SHA256
```

В каждом режиме [проверка установщика](../scripts/test-windows-installer.ps1) сверяет файлы по SHA-256, проверяет ярлык в меню «Пуск» и запускает справку CLI. При первой установке ярлык на рабочем столе отключён. Повторный запуск с `/TASKS=desktopicon` проверяет создание ярлыка и сохранение режима без явного указания области. После удаления проверяются каталог, ярлыки и запись удаления в реестре. Выходные файлы выпуска — автономный клиент, ZIP, установщик и `SHA256SUMS.txt`.

Для тихой установки используйте `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` с `/CURRENTUSER` или `/ALLUSERS`. Клиент автоматически не запускается. Для ручной проверки откройте установщик из обычной учётной записи, проверьте выбор режима и запрос прав для общей установки. Проверьте завершение с установленным и снятым флажком **Запустить OPCLook**. Между проверками разных режимов удаляйте тестовую установку.

### Проверка обновлений из клиента

Клиент читает `releases/latest` из GitHub API. Ожидается стабильный тег `vX.Y.Z` и ровно один файл выбранного типа с опубликованными размером и `digest` в формате `sha256:…`. Имена в [сценарии выпуска](../scripts/build-windows-release.ps1) и [клиенте](../src/updates/feed.rs) должны совпадать. Сборка для установки определяется по файлам Inno Setup `unins000.exe` и `unins000.dat`, переносимый комплект — по соседним `opclook-cli.exe` и `opclook-nethelper.exe`. В остальных случаях предлагается отдельный EXE. Все типы пакетов доступны по ссылке **Все выпуски**.

Отдельная проверка обращается к GitHub, запрашивает актуальный выпуск от имени более старой версии, скачивает установщик во временный каталог и сверяет данные. Запуск установщика в этот тест не входит.

```powershell
cargo test --locked -p opclook --lib check_public_release_and_verify_installer -- --ignored --nocapture
```

### CLI под Windows x86

```powershell
rustup target add i686-pc-windows-msvc
cargo build --locked --release -p opclook-cli --target i686-pc-windows-msvc
```

Эта конфигурация собирает только консольный клиент. Закреплённая ревизия Rune использует несовместимые типы в обработчике буфера обмена Win32.

## Проверки и снимки

```powershell
cargo fmt --all -- --check
cargo test --locked -p opclook --features ui-snapshots
cargo test --locked -p opclook-backend -p opclook-engine -p opclook-contract -p opclook-locale -p opclook-cli
$env:OPCLOOK_SCREENSHOTS = "$PWD/screenshots"
cargo test --locked -p opclook --features ui-snapshots --lib render_desktop_gallery -- --ignored
```

Для Linux установите зависимости из задания `linux` в [workflow](../.github/workflows/windows-x64.yml) и выполните `bash scripts/check-linux.sh`. В Linux при ручном запуске Cargo задайте цель хоста явно.

```bash
export CARGO_BUILD_TARGET="$(rustc -vV | sed -n 's/^host: //p')"
OPCLOOK_SCREENSHOTS="$PWD/screenshots" cargo test --locked --workspace \
  --exclude opclook-nethelper --features opclook/ui-snapshots --lib render_desktop_gallery -- --ignored
```

Галерея использует тестовую сессию в памяти. Снимки создаёт CPU-рендерер Rune из тех же представлений, что использует приложение.

## GitHub Actions

В pull request задание `windows` сохраняет на семь дней отладочный комплект `OPCLook-Windows-x64-debug` и проверенный мастер `OPCLook-Windows-x64-setup-debug`. Для проверки шагов мастера на чистой Windows распакуйте второй архив и запустите файл с окончанием `-Setup-x64-debug.exe`. Публикация выпуска выполняется отдельно после слияния.

Для отдельного прогона на пяти локальных серверах SDK выполните на Linux из корня проекта следующую команду. Тест использует временные каталоги и свободные порты обратной петли.

```bash
cargo test --locked --target "$(rustc -vV | sed -n 's/^host: //p')" -p opclook --features ui-snapshots --lib ua_lifecycle_tests::lifecycle_4_plus_1 -- --ignored --nocapture
```

Для нового выпуска подготовьте одним коммитом в `main` следующие изменения.

1. Увеличьте версию графического клиента `opclook` в корневом `Cargo.toml`, обновите запись этого пакета в `Cargo.lock` и проверьте `cargo metadata --locked --format-version 1`.
2. Добавьте новый файл `docs/releases/<версия>.md` без префикса `v`. Обновите названия файлов в README и ссылку на описание выпуска. Убедитесь, что тег `v<версия>` ещё свободен.
3. Проверьте, что `git diff --cached --name-status --diff-filter=A -- docs/releases/` перед коммитом показывает новый файл с нужной версией. После слияния workflow сравнивает `HEAD` с первым родителем. Если файл не добавлен, задание `package` может завершиться успешно с пропуском сборки и публикации.

После отправки в `main` проверьте выполнение шага сборки внутри `package` и задания `publish`. Для сборки выпуска в CI используются ThinLTO и 16 единиц генерации кода. Задание публикации получает право записи только после успешных проверок Windows, Linux, CLI Win32 и упаковки. Загруженные артефакты сверяются с SHA-256. Тег выпуска привязан к проверенному коммиту. Повторный запуск с уже существующим тегом не заменяет файлы релиза.
