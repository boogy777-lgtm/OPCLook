# Сборка и выпуск OPCLook

## Windows x64

Понадобятся rustup, компоновщик MSVC и Windows SDK. Для упаковки установите 64-разрядный PowerShell 7 и `cargo-about` версии 0.9.3. Rust фиксируется в `rust-toolchain.toml`, ревизии Rune и Ronbb — в `Cargo.toml`, версии зависимостей — в `Cargo.lock`. Выполняйте команды в корне репозитория.

```powershell
rustup target add x86_64-pc-windows-msvc
cargo run --locked -p opclook --bin opclook
cargo install cargo-about --locked --version 0.9.3
./scripts/package-release.ps1 -Configuration release
```

В `target/x86_64-pc-windows-msvc/release/package` появятся `opclook.exe`, `opclook-cli.exe`, сетевой помощник, лицензия, отчёт `THIRD-PARTY-LICENSES.html` и документация. Команда собирает три программы за один вызов Cargo. Для профиля `release` статическая компоновка CRT включается только для целевой платформы. Удалите глобальные `RUSTFLAGS` и `CARGO_ENCODED_RUSTFLAGS` перед сборкой, иначе они перекроют параметры платформы. Переменные `OPCLOOK_CHECK_ONLY_SKIP_RESOURCES` и `OPCLOOK_HELPER_TEST_NO_MANIFEST` допустимы только при проверках. В рабочей сборке они должны отсутствовать.

### Комплект с установщиком

Установите Inno Setup 6 с русским языковым файлом. Выполняйте проверку на чистой тестовой машине Windows x64. Сценарий действительно устанавливает и удаляет OPCLook в стандартных каталогах. По умолчанию он проверяет личную установку. Параметр `-TestAllUsers` дополнительно проверяет общую установку и требует прав администратора.

```powershell
$stage = "$PWD/target/x86_64-pc-windows-msvc/release/package"
./scripts/build-windows-release.ps1 -PackageDir $stage -Destination "$PWD/dist" -TestAllUsers
Get-FileHash ./dist/*.exe, ./dist/*.zip, ./dist/*.html -Algorithm SHA256
```

Без `-PackageDir` сценарий сначала вызовет `package-release.ps1`. При наличии установщика 0.3.1 укажите путь к нему через `-PreviousInstaller`. Сценарий проверит обновление в каждой выбранной области. Для локальной подписи используйте `-SigningThumbprint` с отпечатком сертификата из личного хранилища и установленный Windows SDK с SignTool.

[Проверка установщика](../scripts/test-windows-installer.ps1) сверяет хеши файлов, проверяет CLI, ярлыки и `PATH`, меняет состав, повторяет установку и удаляет её. Документ, добавленный в папку пользователем, должен сохраниться при отключении документации. Сценарий сравнивает содержимое ZIP с тем же каталогом, из которого собран установщик. В `dist` появятся установщик, ZIP, отдельный клиент, лицензии сторонних компонентов и контрольные суммы.

#### Параметры Inno Setup

| Назначение | Параметры |
|---|---|
| Тихий режим без запуска клиента | `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` |
| Область установки | `/CURRENTUSER` или `/ALLUSERS` |
| Готовые наборы | `/TYPE=full` (все компоненты) или `/TYPE=minimal` (клиент и лицензии) |
| Выборочный набор | Например, `/COMPONENTS="main,cli"`. Доступны `main`, `cli`, `nethelper` и `docs`. Клиент `main` обязателен |
| Ярлык на рабочем столе и папка CLI в PATH | `/TASKS="desktopicon,addtopath"`. Вторая задача доступна при выборе `cli` |

При первой установке без параметров мастер выбирает полный комплект, обе задачи отключены. При обновлении без явного выбора Inno Setup сохраняет прежний состав и задачи. Команда **Обновить и перезапустить** передаёт `/SILENT /NORESTART /NOCLOSEAPPLICATIONS /SP- /LOG /RESTART=1` и `/OPCLOOKPID=<PID>`. Мастер ждёт до 15 секунд, пока завершится запросивший обновление процесс. Он не закрывает другие экземпляры. При успешной установке клиент открывается снова.

Для ручной проверки откройте мастер из обычной учётной записи, проверьте выбор области, состав полной установки и запрос прав для общей установки. Проверьте завершение с установленным и снятым флажком **Запустить OPCLook**. Между проверками разных областей удаляйте тестовую установку.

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

Эта конфигурация собирает только консольный клиент. Для его работы требуется GUI x64 под той же учётной записью. Закреплённая ревизия Rune использует несовместимые типы в обработчике буфера обмена Win32.

Для автономного измерения размера собирайте `cargo build --locked --release -p opclook-cli` отдельно от GUI. В Linux для замера RSS и PSS простаивающего процесса после инициализации запустите `cargo test --locked --release -p opclook-cli --test process local_listener_ -- --nocapture` с указанием Linux-цели через CARGO_BUILD_TARGET. В этом тесте сообщения принимает локальный тестовый обработчик. Расход памяти OPC и окна в замер не входит.

## Проверки и снимки

```powershell
cargo fmt --all -- --check
cargo test --locked -p opclook --features ui-snapshots
cargo test --locked -p opclook-backend -p opclook-engine -p opclook-contract -p opclook-locale -p opclook-cli -p opclook-control --features opclook-control/server
cargo test --locked -p opclook-cli --bin opclook-cli response_forwarding_allocations -- --ignored --test-threads=1 --nocapture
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

Linux проверяет, совпадает ли встроенная панель Live Monitor с результатом сборки из текущих исходников, словарей и ограничений `opclook-control`. При изменении этих параметров выполните в `crates/cli/monitor` команды `npm ci --ignore-scripts --no-fund --no-audit`, `npm run build` и `npm run check`. Включите обновлённый `index.html` в тот же коммит. Для запуска OPCLook установка Node.js не требуется.

В pull request скачайте артефакт **Windows-x64**. Внутри находится сборка с оптимизациями выпуска. Для ручной проверки откройте файл с окончанием `-Setup-x64.exe`.

1. `build-windows` собирает три EXE с ThinLTO и 16 единицами генерации кода, создаёт отчёт о лицензиях и проверяет через `dumpbin` отсутствие динамической зависимости от MSVC CRT. Артефакт `Windows-x64-stage` хранится один день.
2. `package` использует готовые файлы, проверяет SHA-256 установщика 0.3.1, запускает проверки в обеих областях и формирует `Windows-x64`. На выделенной машине GitHub проверяется и явный перезапуск клиента. В pull request ключ подписи не используется.
3. `publish` работает только в `main` после успешных проверок Windows x64, Linux, CLI Win32 и упаковки. Задание сверяет состав комплекта и SHA-256, создаёт аттестации происхождения файлов публичного репозитория и публикует выпуск с тегом проверенного коммита.

Для подписи на `main` предусмотрены секреты `WINDOWS_CERTIFICATE` (PFX в Base64) и `WINDOWS_CERTIFICATE_PASSWORD`. При наличии сертификата SignTool подписывает копии трёх EXE, установщик и деинсталлятор. При отсутствии сертификата сборка остаётся без подписи Authenticode. Происхождение опубликованного файла можно проверить отдельно командой `gh attestation verify OPCLook-0.5.2-Setup-x64.exe --repo boogy777-lgtm/OPCLook`.

Для отдельного прогона на пяти локальных серверах SDK выполните на Linux из корня проекта следующую команду. Тест использует временные каталоги и свободные порты обратной петли.

```bash
cargo test --locked --target "$(rustc -vV | sed -n 's/^host: //p')" -p opclook --features ui-snapshots --lib ua_lifecycle_tests::lifecycle_4_plus_1 -- --ignored --nocapture
```

Для нового выпуска подготовьте одним коммитом в `main` следующие изменения.

1. Увеличьте версию графического клиента `opclook` в корневом `Cargo.toml`, обновите запись этого пакета в `Cargo.lock` и проверьте `cargo metadata --locked --format-version 1`.
2. Добавьте новый файл `docs/releases/<версия>.md` без префикса `v`. Обновите названия файлов в README и ссылку на описание выпуска.
3. Убедитесь, что для версии нет существующего тега `v<версия>`. Сценарий проверяет наличие примечаний к выпуску в репозитории и запрашивает тег через GitHub API. Дата добавления примечаний и порядок родительских коммитов при слиянии не влияют на публикацию. Проверки PR не публикуют выпуск.

После слияния проверьте выполнение заданий `build-windows`, `package` и `publish` и пять файлов выпуска. Если тег уже существует, проверка `main` может завершиться успешно с пропущенными `package` и `publish`. Сборка из pull request при этом остаётся в Actions с прежним номером. Для выпуска нужен новый номер версии. Не перемещайте старый тег. Ошибки GitHub API, кроме 404 для отсутствующего тега, не считаются разрешением на публикацию.

Сверьте тег выпуска с коммитом `main`. Для проверки возьмите артефакт `Windows-x64` из того же запуска, что и `publish`. В нём `SHA256SUMS.txt` должен содержать по одной строке для Setup, Portable, отдельного EXE и лицензий. Сопоставьте размер и SHA-256 каждого из пяти файлов, включая сам список сумм, с полями `size` и `digest` в выводе `gh release view v<версия> --json url,assets`. Все файлы должны иметь состояние `uploaded`. Клиент начинает выбор пакета только после сравнения версий. Сравнение двух локальных EXE с одним номером версии не участвует в поиске обновлений.
