# Текущий статус

## 22.12.2026 — R3, Rune и Ronbb/rust_opc

Графический клиент и пакет для Windows переведены на x64. CLI проверяется отдельно для x64 и x86. Прежние компоненты egui, eframe и Softing исключены из графа сборки. Обход адресного пространства и подписки DA используют COM-интерфейсы Ronbb. Для OPC UA сохранён async-opcua.

- Локально пройдена проверка типов всего workspace для Windows x64, включая тесты и диагностические программы. Ресурсы и манифест помощника при кросс-проверке отключены. Проверка CLI и бэкенда DA для Windows x86 пройдена.
- Linux, библиотека бэкенда — 278 тестов пройдено, 1 пропущен. Включены обмен с локальным сервером UA и проверки маршрутизации событий.
- Требуются запуск пакета и COM-тестов на Windows, проверка фактического сервера DA и межпроцессных обратных вызовов. Массивы и BYREF в DA не поддерживаются. Для успешной записи доступна только детализация, которую предоставляет клиент Ronbb.
- Новые тесты Rune заменяют проверки виджетов egui. Перенос всех старых сценариев взаимодействия один к одному не подтверждён.

[Архитектура и стендовые проверки](rune-rust-opc.md). Разделы ниже отражают историю предыдущих версий.

## 2026-11-05 — #12 CLOSED: full permitted UA 22 PASS / 1 external stand FAIL

Serial numeric-loopback CODESYS suite: **22 passed / 1 failed**; только LDS
preflight `MISSING_TEST_STAND`, 127.0.0.1:4841 refused10061. Один hostname-localhost
case excluded по ограничению владельца, не ослаблен/не PASS. S03 sample/proxy
отдельно **2/2**, не CODESYS. После LDS fail остальные binary реально выполнены;
истечения demo во время прогона не наблюдалось. Только разрешённый CMD писался,
process-level finally после обоих write binary подтвердил CMD0/state0 Good.
[Exact table/cleanup evidence](testing/ua-full-live-2026-11-05.md).

После warning/build-guard cleanup первый rebuild заблокирован ENOSPC112/LNK1180,
не принят. Освобождены только собственные failed linker PDB, исходники и чужие
изменения не удалены. Повтор в owned D: target/temp (debug symbols/incremental
off, dev assertions unchanged) **PASS**: no-hook build185.06с/0 Rust warnings;
backend292/0/1 (unit97.97с, Cargo173.00с); root269, UI262+16+21+19, CLI21,
S03 sample2/2, guards3/3 (Cargo164.80с). Hooks/no-env actual Cargo negative
ожидаемо101 с ясной ошибкой; regression build.rs5/5. С реальным hook SDK:
19 backend test exe слинкованы --no-run27.50с; native-live/lease stand build
PASS9.13с, stand fact/mock5/5. Это не повтор COM interop execution/cleanup.
Пять native warning diagnostics сохранённых используемых fixture APIs scoped
annotated (0 API удалено), UI scope metadata теперь cfg(test); production и
root/hook build без этих warnings. Standalone probes всё ещё имеют свои unused
API warnings. Fmt/diff-check PASS. [#12 CLOSED completed](https://github.com/boogy777-lgtm/OPCLook/issues/12)
только test-side scope, existing comment updated без дублей;
LDS/mDNS остаётся external stand gate, не «23/23 PASS». Remote DA, Async,
owner-closed N1 legal residuals и exact-head CI не приняты этим прогоном.

C: остаётся почти заполненным; успешная проверка использовала D: target/temp,
а не исправила ёмкость C:. Дальнейшие сборки не направлять обратно в C: target
без освобождения места владельцем; чужие caches/исходники не чистились.

## 2026-11-05 — current console runtime: CMD write-push/restore PASS

Пользователь исправил запуск runtime на console/user profile (причина прежнего
LocalSystem failure сообщена владельцем, не воспроизведена отдельно). Fresh
Good baseline: `GVL_Emulator_Additions.Cmd_ChokePanelActive=0`, соседний
`ChokePanelActiveSwitch=0`. Новый exact-pair тест: CMD 0→1→0, restore Write сразу
после target Write без Read/sleep/push wait, accepted на 10.5219/20.9832 мс от
начала цикла; Good readback=0, **1/1 PASS, 1.29 с**. State наблюдался 0/Good,
queued push мог быть initial snapshot; семантика перехода не утверждается.

Только после отдельного CLI подтверждения restore запущен исходный
`OPCUA_TEST_WRITE_NODE` write-push: **1/1 PASS, 2.16 с**, baseline0→target1,
subscription push I64(1)/Good, source/server 17:23:28.696 UTC; restore0/Good.
После каждого теста независимый CLI Read: CMD=0/Good, state=0/Good. Всего
**4 Write операции, только этот CMD** (две target + две restore), state не писали.
Panic-safe cleanup scope сохранён; fresh offline guards **3/3**; live fault
не инжектировался. Другие теги/PLC settings/security configuration не менялись.
[Exact NodeIds/evidence](testing/codesys-cmd-write-proof.md). #12 обновлён;
#21 локальный Session blocker устранён на этом стенде, issue CLOSED (completed).
Full suite не повторён;
fmt/diff-check PASS. Remote DA OPEN без стенда, production Async и exact-head CI
не приняты. Прежние failure записи ниже — история, не текущий verdict.

## 2026-11-05 — newest CMD follow-up: Session policy BLOCKED (#21)

TCP/discovery восстановлены, но рабочая UA Session не получена. Четыре baseline
CLI Read выбранной пары `GVL_Emulator_Additions.Cmd_ChokePanelActive` /
`ChokePanelActiveSwitch` закончились timeout (Auto и explicit None/None).
Fresh numeric discovery 1/1 PASS (0.11 с), fresh read-only CurrentTime push
0 passed / 1 failed (25.05 с), до Connected сохранён SDK event
`Stopped { status: 2153054208 }` = `0x80550000 BadSecurityPolicyRejected`.
Причина/точная handshake-фаза не установлены; TCP open не означает Session ready.
Baselines неизвестны; **0 Writes, 0 write-push mutation executions**, state
transition не измерен, restore не требовался. PLC/security configuration не менялась.
Новый реальный failure вне исходных пяти #12 вынесен в
[#21](https://github.com/boogy777-lgtm/OPCLook/issues/21),
[exact NodeIds/evidence](testing/codesys-policy-blocker.md). #12 обновлён без дубля.
Remote DA OPEN без стенда; ранние PASS ниже исторические, CI pending.

## 2026-11-05 — latest CMD follow-up: runtime BLOCKED

Пользователь разрешил CMD mutation/state observation. По ранее прочитанному live
дереву выбрана кандидатная пара `GVL_Emulator_Additions.Cmd_ChokePanelActive` /
`ChokePanelActiveSwitch`; полные NodeId в [#12 evidence](testing/issue-12-update.md).
Два свежих CLI Read на `opc.tcp://127.0.0.1:4840` отклонены с
`BadCommunicationError` / ConnectionRefused 10061. Baseline не получен, поэтому
**0 Writes, 0 write-push прогонов**, state transition не наблюдался, restore
не требовался. Нельзя писать без известного исходного значения. PLC runtime,
конфигурация и логика не менялись. Текущий blocker — недоступный локальный UA
runtime, а не отсутствие CMD-разрешения. Прежние PASS ниже не доказывают текущую
доступность. Remote DA OPEN: стенда нет, acceptance не заявлена.

## 2026-11-05 — write authorization follow-up: safety gate BLOCKED

После расширенного разрешения на write просмотрено живое дерево CODESYS и
локальные исходники/символьный экспорт. Кандидат `MAIN_PRG.reserve_int`
читается как `I64(1)`, Good, INT ReadWrite в локальном XML. Но архив описывает
его как cmd/state заглушку неподключённых сигналов, не disposable независимый
тестовый регистр. IDE bridge недоступен; соответствие active project и отсутствие
управляющих/I/O связей не подтверждены. Старые emulator type-test stubs не
совпадают с live MAIN_PRG и не выданы за deployed source.
Остановлено до записи: **0 PLC Writes, 0 новых write-push прогонов**, тег для
мутации не выбран, восстановление не требовалось. Нужен disposable тег от
пользователя либо явное подтверждение независимости/безопасности кандидата.
Подробности: [#12 evidence](testing/issue-12-update.md). Remote DA — OPEN внешний
blocker: стенда нет, acceptance не заявлена. Прежние test counts ниже не повторены.

## 2026-11-05 — #12 test-side continuation; N6 остаётся PARTIAL

TCP `127.0.0.1:4840` открыт. Issue #12 и комментарий 2026-11-03 прочитаны;
исходные dirty N3/N4/N5/N6 изменения сохранены, commit/push не выполнялись.
`ua_lifecycle` и `ua_security` отправляют discovery с `Owner::Discovery`.
Variables oracle теперь сравнивает точные NodeId: Variables из All плюс
отдельный Objects browse, а не ошибочное «только Item» или число узлов.

`ua_subscription` больше не перебирает и не пишет случайные writable PLC-теги.
Нужен operator-approved disposable `OPCUA_TEST_WRITE_NODE`; проверяются writable,
Good baseline и фактический baseline push. Trial Write удалён, значит нет
trial→restore→repeat-target race. Read/Wrote сопоставляются по RequestId, push —
по Connect origin; bounded inbox не теряет push до Wrote и сохраняет диагностику.
Cleanup scope при panic выполняет acknowledged restore и Good readback до
Disconnect; провал restore остаётся ошибкой с требованием проверки оператором.
Runtime/network loss не позволяет клиенту гарантировать физическое восстановление.
Offline guards restore-on-panic/restore-error/distinct bounded targets — 3/3.

Измерено последовательно на CODESYS, i686 (`--test-threads=1`): lifecycle 1/1,
security 3/3, typed security_live 2/2, types 5/5, subscription
push/reconnect/negotiated 3/3, smoke 2/2, numeric-loopback search 1/1, large 1/1,
refresh-speed 1/1: **19 distinct passed** (повторные запуски не сложены).
Large: 46 browses, 482 items, Read 120/120 Good; refresh Browse 10.3591 мс.
Нет Views: типовой тест подтверждает только graceful absence, не View execution.
Новый N5/O01 CODESYS metadata test — 1/1, 1.18 с: requested/revised publish
1000/1000 мс, lifetime 60/60, keepalive 20/20, sampling -1/1000 мс, queue 1/1,
valid=true. Changed-counter/filter/queue/recovery/initial-Bad gaps этим не закрыты.

Два отдельных prerequisite-прогона **FAILED, не PASS**: LDS на `127.0.0.1:4841`
отсутствует (10061), approved disposable write-тег не задан. Вывод явный
`MISSING_TEST_STAND`; ни PLC Writes, ни broad mDNS не выполнялись. `ua_write`
не запускался: его default arbitrary writable probing небезопасен без approved
fixture и собственного panic-safe restore. Hostname-localhost search исключён.
Полный live suite не объявлен зелёным; live write-push/restore и LDS открыты.

[#12 update и безопасная команда](testing/issue-12-update.md): после initial
credential timeouts неинтерактивный Git credential сработал; опубликован
[один комментарий](https://github.com/boogy777-lgtm/OPCLook/issues/12#issuecomment-6657390793)
в существующем issue, без дублей. Issue остаётся OPEN.
`Binding::scope` warning остаётся вне native migration scope. Remote/vendor DA,
production Async и exact-head CI остаются открыты; N1 owner closure не менялась.

Полный offline повтор PASS: `cargo test -j 2` — 171.61 с (root lib 269,
UI 262+16+21+19, CLI 21, S03 2/2, новые guards 3/3); отдельный backend —
292 passed / 0 failed / 1 ignored, 72.03 с unit time / 85.80 с Cargo wall time.
Native feature live targets в этом offline запуске по 0 tests — это не повтор DA.
После финальных deadline-order/comment правок harness: targeted offline 3/3 и
subscription live 3/3 + security_live 2/2 PASS. `cargo fmt --all -- --check` и
`git diff --check` PASS. Новых failures вне #12 не наблюдалось.

## 2026-11-05 — N4 CLOSED: production DA на native SDK

**N1.LICENSE CLOSED BY OWNER DECISION**, не юридическое заключение: grant и
release notices остаются неразрешёнными. **N4 production switch закрыт:**
Windows DA всегда выбирает `softing_da.rs`; legacy `da.rs`, `com.rs`,
`da_variant.rs` и `opc/` удалены. Vendored no-hook x86 bridge из pinned SDK
5130e763 с двумя reviewed patches и official OPCF inputs лежит в
`native/softing-da/lib/i686-pc-windows-msvc`; `build.rs` использует его, если
`SOFTING_RUNTIME_LIB_DIR` не задан. `cargo build --release` без env — PASS,
3m 13s.

Исправлен discovery-дефект: устаревшая 32-битная запись
`opcdaclientopcda.OPC.1` с незарегистрированным CLSID заставляла SDK browser
возвращать `REGDB_E_CLASSNOTREG` и скрывать все здоровые серверы. Runtime
теперь пропускает неразрешимые ProgID, ставит flag bit 1, Rust пишет
предупреждение. До фикса `sdk_gateway_live` — 0/1
(`DaServerListHostUnavailable`, `Native(-2147221164)`); после — 1/1 за 2.16 с,
fixture найден, strict cleanup PASS.

| Native gate | Результат | Время |
| --- | --- | --- |
| `sdk_gateway_live` (vendored no-hook) | 1/1 | 2.16 с |
| `sdk_late_reconnect_live` | 1/1 | 0.44 с |
| `sdk_late_callback_live` | 1/1 | 0.28 с |
| `sdk_session_isolation_live` | 1/1 | 0.79 с |
| `sdk_pending_shutdown_live` | 1/1 | 5.52 с |

У всех — server exit 0, unregister server/proxy и strict fixture cleanup PASS.
Offline без env: backend 292 passed / 0 failed / 1 ignored за 73.46 с (снижение
322→292 — удалённые вместе с legacy COM/VARIANT кодом unit tests; shared/native
тесты сохранены); root 269, UI 262+21+16+19, CLI 21, S03 2/2; CODESYS
`ua_smoke` 2/2, `ua_search` 2/2, `ua_write` 1/1; `cargo fmt` и
`git diff --check` PASS.

Внешние residuals, не блокирующие production switch: remote OPCEnum/DCOM/auth
и независимый vendor/physical DA не приняты; production Async остаётся
Unsupported; N1 grant/notices не разрешены юридически; exact-head CI pending.
Известные #12 не перепроверялись в этом финальном прогоне.

## 2026-11-05 — N4 switch: история до финального verdict

N1.LICENSE **CLOSED BY OWNER DECISION (2026-11-05)**, не юридическое
заключение: вопросы grant и release notices сохранены в license-closure.md.
N4 остаётся OPEN до сборки и повторных проверок текущего дерева. Перевод DA
на SDK и удаление legacy находятся в работе; remote OPCEnum/DCOM/auth и
независимый vendor не приняты, production Async остаётся Unsupported.
Повторный hook fixture: `sdk_late_reconnect_live` 1/1 после одной неудачной
попытки с SDK event deadline, cleanup PASS; `sdk_pending_shutdown_live` 1/1,
cleanup PASS. `sdk_gateway_live` 0/1: локальный discovery не нашёл fixture;
cleanup выполнен. Причина не установлена, N4 не закрыт. Для production
вендорена новая no-hook сборка с official OPCF inputs; она не совпадает с
hook-enabled legacy-control библиотекой fixture.
Повторный CODESYS UA live без `SOFTING_RUNTIME_LIB_DIR`: `ua_search` 2/2,
`ua_smoke` 2/2, `ua_write` 1/1 PASS; это не DA interop.
`cargo build --release` для i686 без `SOFTING_RUNTIME_LIB_DIR`: PASS, 4m 41s.
Backend без env: 292 passed, 0 failed, 1 ignored; fixture без feature — 0.
`cargo test -j 2` без env: root 269/269, затем UI 259 passed / 3 failed
из-за прежних ожиданий legacy DA capabilities. Три UI assertions обновлены
под native capability; целевой acquisition запуск 10/10 PASS (252 filtered).
Повтор всего набора: root 269/269, UI interactions 262/262, но CLI 20/21:
тест ожидал отказ DA read-after-write. Ожидание скорректировано по платформенной
capability; отдельный CLI 21/21 PASS. Финальный повтор `cargo test -j 2` без
env PASS: root 269, UI interactions 262, UI nav/table/theme 16/21/19, CLI 21,
S03 2/2; ignored live/performance тесты перечислены в выводе Cargo.
Исторические разделы ниже описывают старый selector и не являются статусом
текущего незакоммиченного дерева.

## 2026-11-05 — N6 PARTIAL: матрица и границы приёмки

[Построчный индекс G/D/E/S/T/C/U/M/A/O](testing/acquisition-evidence-matrix.md)
связывает требования, entry points и evidence; explicit open не означает, что
соответствующий код непременно отсутствует. [CI checklist](testing/n6-exact-head-ci.md):
точный CI pending — HEAD `b4bc7245c5a7788c0e8f171f06507242d2a99394` плюс
незакоммиченные изменения, push не разрешён. N1.LICENSE позже закрыт
владельцем; N4 на момент N6 был OPEN и позже закрыт (см. выше), строка о
default legacy историческая.
Измерено на данном дереве: fmt PASS; `cargo test -j 2` PASS (root 269,
UI 262+21+16+19, CLI 21, S03 2/2; сетевые ignored отдельно); backend
322 passed / 0 failed / 1 ignored,
79.85 с, native feature tests в этом запуске по 0; CODESYS `ua_search` 2/2,
`ua_smoke` 2/2, `ua_write` 1/1. Общая команда search включает отдельный
localhost-тест, вопреки общему совету README использовать numeric loopback;
это явно заявленный пользователем командный запуск, не доказательство remote.
Известные #12 остаются открытыми. N3 fixture результаты ниже не перезапускались.

## 2026-11-05 — итог N3–N5: N3.LIFETIME и N5 закрыты (N4 тогда OPEN; закрыт позже)

Решение родительской сессии по трём последовательным агентам (GPT-6.1 Terra
High). Коммитов и push нет; изменения остаются в рабочем дереве.

| Шаг | Verdict | Доказательство |
| --- | --- | --- |
| N3.LIFETIME | **CLOSED, local fixture scope** | Реальные Win32 SDK/COM тесты: `sdk_late_reconnect_live` 1/1 0.38 с, `sdk_late_callback_live` 1/1 0.27 с, `sdk_session_isolation_live` 1/1 0.87 с, `sdk_pending_shutdown_live` 1/1 5.88 с; strict fixture cleanup PASS. Покрыты held callback 88 через Disconnect и same-ID новый Connect/registration, отсутствие 88 в новом epoch, 77→99 и FreshRead99, remove/re-add, независимость двух сессий, bounded pending shutdown 5.0005272 с. |
| N4 | **CLOSED, production switch** (закрыт позже, см. верхнюю запись) | Windows DA всегда native; legacy COM удалён; vendored no-hook bridge и сборка без env; gateway/reconnect/remove-readd/isolation/pending shutdown 1/1, strict cleanup PASS. Remote/vendor DA и production Async — внешние residuals. [План](testing/native-sdk/n4-switch-readiness.md). |
| N5 | **CLOSED, SDK ownership/audit scope** | Locked `async-opcua` 0.19 свёрнут с O01–O28/OF01–OF12; второго Publish/ACK/Republish/Transfer/alias owner не найдено; удалён мёртвый wrapper `report_negotiated`; CLI/UI теперь раздельно показывают requested/revised lifetime/keepalive с unknown и invalid; sample-server maxAge/negotiated 2/2, filter/interval 3/3, limits 2/2. Явные protocol gaps остаются видимыми ниже и вынесены в R2.6/recovery, а не выданы за N5 closure. [Карта](testing/ua-n5-partial-audit.md). |

Остаточные открытые пункты: production Async, remote/vendor DA interop,
R2.6/O-matrix, N6 exact-head CI и известные test-side дефекты #12. N1 закрыт
владельцем; N4 production switch закрыт позже (см. выше).
N3 local proof не назван remote: другие серверы, произвольные crash interleavings
и never-return teardown остаются внешними гейтами N3-interop/N4.

Проверки текущего дерева: `cargo test -j 2` — root 269, UI 262+21+16+19,
values 6, CLI 21, `s03_ua_timeout_live` 2/2, остальные интеграционные зелёные;
`cargo test -j 2 -p opclook-backend` — 322 passed / 0 failed / 1 known ignored
за 80.69 с; `cargo fmt --all -- --check` — PASS. Живой CODESYS
`127.0.0.1:4840`: `ua_smoke` 2/2, `ua_search` 2/2, `ua_write` 1/1,
`ua_subscription_resumes_after_reconnect` 1/1. Известные #12
(write-push, stale Variables-filter, discovery Owner::Session, LDS timeout)
не перепроверялись в этом финальном прогоне и остаются открытыми.

## 2026-11-05 — N5 продолжение: история до финального verdict

[Карта O01–O28 / OF01–OF12](testing/ua-n5-partial-audit.md) разделяет
исторические, source-only и live свидетельства и явные gaps. Найдено отсутствие
requested/revised lifetime, keepalive и validity в CLI/UI: CLI JSON и
локализованная панель дополнены; unknown не выдаётся за revised success.
На локальном **async-opcua sample server**, не CODESYS: maxAge/negotiated 2/2,
filter/interval 3/3, Read limits 2/2. По сообщению родительской сессии полный
backend 322 passed/0 failed/1 ignored за 80.69 с; прежний scan timeout —
transient, targeted повтор 1/1. Эти данные не закрывают потребность в
CODESYS-specific проверках negotiated/filter/limits/initial result. N5 OPEN:
см. O02–O09/O11–O12/O17/O22 gaps и recovery ledger; alias не используется.
Результаты известных #12 и ошибочный localhost-поиск ниже сохраняются.
Targeted CLI regression 1/1, UI headless panel 3/3; `cargo fmt --all -- --check`
и `git diff --check` прошли на изменённом дереве. Это не полный новый suite.
PNG visual QA не выполнена: `cargo test -j 2 --features ui-snapshots --test
ua_metadata_panel ua_acquisition_revised_facts_snapshot -- --ignored --exact`
не собрался (i686 Windows, `wgpu-hal 30.0.1` / `gpu-allocator 0.28.0`,
несовместимые типы `windows` 0.61 и 0.62); снимок не создан и не просмотрен.
Дополнительно `u2_unknown_node_is_reported_as_error_and_valid_node_delivers_values`
на sample server прошёл 1/1 за 23.98 с; он не проверяет O22 successful
registration с последующим Bad_NotReadable и не является CODESYS-прогоном.

## 2026-11-05 — N5: OPEN, частичная сверка

[Частичная карта SDK/адаптера](testing/ua-n5-partial-audit.md): удалён только
неиспользуемый wrapper `report_negotiated`, активный revision-scoped путь не
менялся. Полная сверка O/OF, capability и consumers, доказательство отсутствия
прочих дубликатов и недостающие negotiated/live cases остаются открыты.
`cargo fmt --all -- --check` прошёл после изменения; `cargo test -j 2` прошёл
до удаления wrapper (workspace default members, не отдельный backend gate).
Повтор после изменения **не прошёл**: `test_isolation::headless_tests_use_private_settings_and_pki`
упал на `the private PKI store was used`; cargo остановился на этом наборе,
следующие тестовые бинарники не запускались. Причина не установлена; параллельно
шли и другие тестовые процессы. CODESYS: search 2/2,
smoke 2/2, subscription 1/2, types 4/5, write 1/1. Известные #12: write-push
timeout и stale Variables-filter; не исправлялись и не объявляются успехом.
Отдельный `cargo test -j 2 -p opclook-backend`: 321 passed, 1 failed,
1 ignored; `bff::ua::tests::loopback_tcp_without_opc_ua_is_not_a_scan_result`
не дождался scan (Elapsed). Причина не установлена; одновременно выполнялись
другие тестовые процессы. Отдельный повтор с полным именем и `--exact`: 1/1
passed за 11.55 с; это не заменяет полный backend gate. SDK sample-server
maxAge и negotiated тесты прошли.
Важно: общий запуск `ua_search` ошибочно выполнил также тест с hostname
`localhost`, несмотря на требование только `127.0.0.1`; он прошёл, но это
нарушение ограничения запуска, а не дополнительное разрешение на такие тесты.

## 2026-11-05 — N4 readiness: OPEN

Source inventory и switch plan: [N4](testing/native-sdk/n4-switch-readiness.md).
Legacy остаётся production default. Блокеры: N1.LICENSE, воспроизводимая x86
SDK/no-hook упаковка и SDK-less сборка, production Async, remote OPCEnum/DCOM/
auth, независимый vendor/physical DA interop, failure/lifetime и parity gates.
Native discovery подключён, но remote не принят. Документационный срез без
нового запуска тестов; результаты N3 ниже сохранены без расширения их scope.

## 2026-11-05 — N3: реальный локальный SDK lifetime gate пройден

На рабочем дереве от `b4bc724` после установки ATL собраны Win32 fixture и
hook-enabled bridge из SDK pin 5130e763 с двумя штатными CI patches (SDK OPC
inputs). Повышенный штатный `run-interop.py` выполнил четыре отдельных запуска;
во всех сервер завершился с кодом 0, unregister server/proxy и strict fixture
cleanup PASS. Измеренное время тестовых процессов:

| Тест | Результат | Время |
| --- | --- | --- |
| `sdk_late_reconnect_live` | 1/1 | 0.38 с |
| `sdk_late_callback_live` | 1/1 | 0.27 с |
| `sdk_session_isolation_live` | 1/1 | 0.87 с |
| `sdk_pending_shutdown_live` | 1/1 | 5.88 с |

Локальный pair33 overlap **закрыт в этом срезе**: старый subscription callback
88 удержан через Disconnect и same-ID новый Connect/registration; после release
нет 88 в новом epoch, пришли 77→99 и FreshRead99, Gateway/SDK cleanup прошёл.
Ответ старого Disconnect ожидается после release, не доказано его завершение
до release. Новый отрицательный test-only deadline case прошёл внутри reconnect;
его намеренно пойманный panic печатается при `--nocapture`. До фикса fail по
исходнику, отдельный before-run не выполнялся.

Isolation измеряет прогресс B при удержанном device Write A. Pending shutdown:
DA TimedOut / UA Joined через 5.0005272 с, SDK Busy до release и finish после
release. Это выбранный локальный timeout сценарий, не общее ограничение OS или
failure/never-return teardown. **Общий N3.LIFETIME остаётся OPEN** для прочих
failure/timeout межсобытийных случаев, remote/other server и полной матрицы;
N4 и production Async не переключались. Предыдущие ATL/UAC записи ниже —
история первой неудачной попытки, не текущий blocker. Raw logs:
`D:\opclook-native\{reconnect,late-callback,isolation,pending-shutdown}.log`.
Это локальное изменённое дерево, не новый exact-head CI и не повтор official-MIT input.
Повторный `cargo test -j 2 -p opclook-backend`: 322 passed, 0 failed,
1 ignored за 78.82 с; без native feature live targets в этом запуске — 0 tests.
`cargo fmt --all -- --check` и `git diff --check` прошли.

## 2026-11-05 — N3: ATL устранён, COM registration не прошла

После установки ATL fixture и hook-enabled bridge собраны Win32: server,
proxy DLL, `softing_da_bridge.lib` и `softing_core_probe.exe` существуют в
`D:\opclook-native`. SDK pin 5130e763; применены два штатных patch CI.
Четыре hook-enabled i686 Rust live targets слинкованы (`--no-run`, 2м08с),
это ещё не их выполнение.
Реальный launcher остановился до запуска server/client: SysWOW64 `regsvr32 /s`
вернул 5; штатный `/u` тоже вернул 5, следовательно strict cleanup не прошёл.
Такой же результат получен при прямой попытке `sdk_late_reconnect_live`.
Процесс Medium Integrity, Administrators — deny-only. Результат gate: не
исполнен, OPEN; причину доступа следует подтвердить повышенным запуском
штатного launcher, не обходя registration/cleanup. Предыдущий ATL blocker ниже
является историей, а не текущим ограничением. Общий N3.LIFETIME/N4 остаются OPEN.

## 2026-11-05 — N3.LIFETIME: повторный аудит и локальный blocker

На исходном `b4bc7245c5a7788c0e8f171f06507242d2a99394` уже существует
`sdk_late_reconnect_live`: это именно запрошенный overlap, а не только старый
remove/re-add. Исторический реальный CI `d401c27d` принял его в обоих COM
inputs (1/1 каждый, 0.33/0.34 с, strict cleanup); это не новый локальный run
или доказательство на текущем HEAD. Повторный source audit: Router отсоединяет
старый worker до Connect, у каждой native subscription свой PushState и epoch;
callback проверяет регистрацию, удалённый SDK item удерживается до закрытия
группы. Подтверждённого нового дефекта и production fix нет. Дублировать
существующий тест не стали: в нём добавлена немедленная проверка 88 для нового
epoch также при ожидании коррелированных ответов. Это усиление test oracle,
не новый production defect. Исправлен test-only deadline: он проверяется и при
непустой очереди; добавлен отрицательный тест с уже истёкшим deadline и
queued event (до изменения этот вызов возвращал event). Также ограничен drain.
Новый regression ещё не исполнялся с SDK. Disconnect отправляется при held callback, но его
ответ ожидается после release; завершение старого teardown до release не заявлено.

Локальная попытка actual SDK: pin `5130e763998189c822882434c43e6be2eb0174cf`,
Win32, VS 2026 Build Tools/MSVC 19.51, Windows SDK 10.0.26100.0. MIDL и proxy
собраны после `vcvarsall x86`, но fixture server/client упали с C1083 на
`atlbase.h` (ATL не найден в установленных Visual Studio). Новый локальный
native run и strict cleanup не выполнены: OPEN для локального подтверждения
текущего HEAD, без отмены исторического CI receipt. Общий N3.LIFETIME остаётся
OPEN: failure/timeout teardown, разные серверы и произвольные гонки не доказаны.
N4 и production Async не переключались.

Измерено на Windows i686: `cargo fmt --all -- --check` и `cargo test -j 2`
прошли; `cargo test -j 2 -p opclook-backend` — 322 passed, 1 ignored,
0 failed, 98.35 с (native live targets без feature выполняют 0 тестов).
`cargo test --test ua_smoke -- --ignored --test-threads=1` — 2/2, 0.32 с.
`cargo check -j 2 --locked -p opclook-backend --target i686-pc-windows-msvc
--features native-da-test-hooks --test sdk_late_reconnect_live` — PASS на
изменённом тесте; это typecheck без линковки и выполнения SDK.

## 2026-11-01 — пара33: native gate принят; SDK audit ограничен

Exact code `d401c27dbed157632425a48e11481062422a52e3` прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41324912191),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41324912229),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41324912172),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41324912165).
Native reconnect test1/1 passed в обоих COM inputs, SDK0.33с/MIT0.34с,
strict cleanup PASS. Новый Connect и registration того же SessionId завершились
при held старом88; после release проверены новый77→99 push/FreshRead99,
нет88 в новом epoch, Gateway Joined и SDK finish. Это local fixture scope,
не remote/vendor/arbitrary-crash proof. Test-only held helper regression
before/fail→after/pass, root real-file runtime stand54/54 passed.
Windows backend317/0/1knownignored/1isolatedfiltered за159.78с.

SDK drain scope остаётся source-only audit: automatic safety check остановил
subscription-mutation diagnostic с причиной possible cybersecurity risk. Нет
повторного запуска, mutation tests0, verified defects/fixes0; исходный gate
не закрыт. Непринятые scratch overlays не опубликованы. Это ограничение проверки,
не найденная уязвимость. Frozen9ba Engine receipts и production pins неизменны.

Следующая34 — UI OnlyVars/IME и migrated UA profile/limited capacity, только
source-reviewed candidates. Остановленные drain/namespace/Cancel2 diagnostics
не входят в выполнение. Production Async Unsupported/default legacy/N4 open.
Итоговый Markdown receipt сохраняет код принятогоd401; дата Asia/Yekaterinburg.


## 2026-11-01 — пара33: native reconnect gate и ограниченный SDK audit

Native N3/A08 добавляет отдельный `sdk_late_reconnect_live`: реальный subscription
callback88 должен оставаться held через Disconnect и новый Connect/registration
того же SessionId. После release требуются новый77→99 push и FreshRead99,
без88 в новом epoch, Gateway Joined и SDK/server/proxy cleanup. Если SDK locks
не позволят точное overlap — gate не считается пройденным. Новых owners,
transport или production Async нет. Test-only held() теперь требует claimed и
unprocessed; старый helper провалил новый assertion, новый прошёл на actual
извлечённом C++ со SDK/WinEvent stubs. Root real-file runtime stand54/54 passed;
реальное i686/COM interleaving пока pending обоих matrix inputs.

R07/O11–O12 ограничен [source-only audit](testing/ua-sdk-drain-scope-audit.md).
Автоматическая проверка остановила dynamic subscription-mutation/drain diagnostic
с причиной possible cybersecurity risk. Его не повторяли: mutation tests0,
verified defects0, accepted fixes0. Source observations не заменяют измерений;
исходный gate открыт. Непринятые scratch overlays не публикуются. Frozen9ba
Engine receipts, production pins/default DA/Async Unsupported и N4 сохранены.

Baseline3bd0c5af прошёл все workflow; его code84396da7 ранее принят9/9. Пара33
требует собственной Windows приёмки. Дата записей — Asia/Yekaterinburg.


## 2026-11-01 — пара32 принята: exact code84396da7,9/9

Exact `84396da7c815f3c1d2b911120eb5eaac58011724` прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41237089913),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41237090071),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41237090037),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41237090066).
Windows backend317/0/1knownignored/1isolatedfiltered за249.56с, включая новый
metadata cardinality guard и обычные O18/O19. Linux root270/0/1knownignored74.38с,
native stand54/54 hooks и owner48/48 nohooks. Неполный первый Linux log не зачтён.

Оба COM inputs прошли forced DA2/DA3 Async Read1/1, SDK0.08с/MIT0.07с,
strict cleanup PASS. Forced=selected512/768, started groups, deltaDA2(1,0),
DA3(0,1), flags0xf, submit/itemS_OK и sample42 подтверждены. Source max_age0;
числовая wire freshness/age и physical DA2-only server не измерялись.

551e8769 завершился6success/1failure/2cancelled: source counter stand не содержал
новые SDK stub declarations, App jobs отменены новым push. Этот head не принят.
Исправлены отсутствовавшие заглушки и добавлены actual-creator assertions;
продуктовый/native runtime code при этом не менялся. Собственный843 CI принят.

Следующая пара33 — только source-reviewed candidates: held subscription callback
через Disconnect/new Connect и SDK-only subscription-set mutation during drain.
Это не выполненные tests или verified defects. Production Async Unsupported,
N4/default DA/pins и frozen9ba research сохранены; namespace/Cancel2 crash
diagnostics не возобновлялись. Итоговый Markdown receipt не меняет код843.
Дата приёмки — Asia/Yekaterinburg.


## 2026-11-01 — пара32: восстановлен fixture counter stand

На551e8769 Linux source-probe выявил stale SDK stubs в существующем
`test-subscription-counters.py`: извлекаемый FixtureCreator уже использует
asyncMaxAge и новые счётчики, а stand их не объявлял. Это compile failure
стенда;551 не принимается целиком. Actual native C++/COM результаты отдельно.
Stand исправлен с сохранением реального извлечённого creator и старых Sync
assertions. Теперь исполняются asyncDevice/asyncMaxAge increments, исключения
initial/cyclic/sync/write/other-tag, оба saturation cases и cache release order.
Before compile-fail и after root pass измерены. Других Python/sh extractors
FixtureCreator не найдено. Backend/native runtime source не менялись; ранее
подтверждённые270/0/1knownignored и54 hooks сохранены. Новый exact-head CI 9/9.


## 2026-11-01 — пара32: metadata Read cardinality и Async DA2/DA3

UA `advertised_read_chunk` принимает cap только из ровно одного Good positive
UInt32. Empty/excess/bad/zero/wrong type сохраняют существующий bounded fallback.
Actual-source before/fail выбрал1 вместо fallback100; after read_limit tests2/2,
обычные live O18/O19 2/2 за8.53с. Data Read excess policy, scope/revision/timeout
не менялись. Это низкая серьёзность: прежний cap уже bounded и сервисный
BadTooManyOperations адаптируется; malformed wire proof отсутствует.

Новый test-only O26 gate принудительно выбирает DA2/DA3 до Connect и запускает
started/advise group, существующий Sync gate остаётся inactive. SDK worker,
manager и single-slot lease прежние. Dedicated fixture counter delta вокруг
одного Async Read различает asyncDevice и asyncMaxAge; initial/cyclic и чтение
самих counter tags не засчитываются. Тест проверяет submit/item facts, matching
callback, sample42 и cleanup в обоих COM inputs. Source review и pinned SDK
route/filter guards прошли. Actual i686 C++/COM и strict cleanup пока pending.
[Границы native proof](testing/native-sdk/async-version-routes.md).

Baseline2b25e48 прошёл9/9, как и предшествующий code5fcaab98. Production Async
Unsupported, N4/default DA и pins не меняются. Frozen SDK Engine research9ba
сохранён; namespace diagnostic не возобновлён. Подтверждённый root full backend:
270passed/0failed/1knownignored за74.38с; native stand54/54 hooks.
Неполный первый Linux log не использован как приёмка; повторный runner
подтвердил cargo_exit0 и одну итоговую строку test result.


## 2026-11-01 — пара31 принята: exact code5fcaab98,9/9

Exact `5fcaab98df0183ad61f7034e9f9198f8131db954` прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41232803418),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41232803478),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41232803411),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41232803483).
Excess data Read regression и O18/O19 прошли Windows, как и deadline repair.
Windows backend316/0/1knownignored/1isolatedfiltered за242.77с.
Оба native admission inputs прошли1/1 за0.03с со strict cleanup PASS:
flags0x7, submitS_FALSE, itemOPC_E_BADRIGHTS, no matching callback observed at
retirement, без выдуманных sample quality/time/VT. Это dedicated local gate,
не production Async или обещание об отсутствии любого позднего callback.

Root Linux backend269/0/1knownignored78.38с, runtime54/54 hooks и48/48 nohooks.
Следующая source-reviewed пара: metadata-cap cardinality и forced Async DA2/DA3;
это ещё не выполненные проверки. Frozen SDK Engine research9ba, namespace,
remote/physical/legal/N4 и production Async остаются отдельными гейтами.
Итоговый receipt изменяет только Markdown, код остаётся принятого5fcaab98.
Дата приёмки — Asia/Yekaterinburg.


## 2026-11-01 — пара30 принята; пара31 подготовлена

Exact code266c683d303f396b67a9e69e054bb27f62c8248d прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41231426756),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41231426901),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41231426880),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41231426739).
Windows backend deadline regression и O18/O19 прошли; оба native facts COM
inputs и strict cleanup приняты. 656 остаётся историческим8/1, исправление
подтверждено отдельным code head. Дата receipt — Asia/Yekaterinburg.

Пара31 готовит следующий пакет: excess data Read → явный Read service error,
source before/fail after/pass, live O18/O19 2/2; native Async admission через
штатный write-only SDK tag, actual Windows ещё pending. Root Linux backend
269/0/1knownignored и runtime54/54 hooks (48/48 nohooks) прошли. Production
Async Unsupported, N4/default DA/pins не меняются; frozen SDK research9ba.


## 2026-10-31 — пара31: UA malformed Read и Async admission

UA data Read больше не принимает лишние результаты как корректный prefix:
excess chunk возвращает явный UaServiceError(Read), не добавляя его значения.
Short response сохраняет прежний prefix/stop и missing-key outcomes. Actual
source/helper regression падала до исправления, после прошла1/1; обычные live
O18/O19 прошли2/2 за8.69с. Это не malformed wire/server proof и не проверка
cardinality cap-query или новых timeout/revision races.

Новый native test-only gate регистрирует штатный write-only SDK tag. Pinned
SDK source ожидает S_FALSE + OPC_E_BADRIGHTS при приёме без request в transaction;
это отличается от accepted callback E_ACCESSDENIED пары30. No-sample facts,
slot retirement и strict cleanup проверяет отдельный i686 live test, включённый
в оба COM inputs. Local runtime54/54 и pinned source/fixture selector guard
прошли; root backend269/0/1knownignored за78.38с и runtime54/54 hooks
(48/48 без hooks) прошли. Actual Windows ещё pending. Production Async Unsupported, pins и N4
не менялись. См. [native proof](testing/native-sdk/async-admission.md).

266c683d публикует deadline repair пары30; exact-head CI принят9/9.
656 сохранил честный8/1, два native facts COM accepted. Frozen SDK Engine
research остаётся на9ba; namespace diagnostic не возобновлён.

## 2026-10-31 — пара30: Windows deadline repair, native facts accepted locally

Exact6564157 завершился8success/1failure. Оба COM inputs прошли новый Async
facts test1/1 со strict cleanup (SDK0.07с,official-MIT0.08с): все четыре cases
дали flags0xf, submitS_OK и admission itemS_OK; ReadDenied получил E_ACCESSDENIED
в callback без sample quality/time/VT. Это callback failure, не измеренный
immediate-admission rejection. В Windows backend O18/O19 тоже прошли, но один
старый deadline test вернулOk42 вместоRequestTimeout (314passed/1failed/1ignored).
Полный656 не считается принятым.

[Deadline proof](testing/ua-deadline-proof.md): Tokio value-first polling может
вернуть result, впервые замеченный после budget. Controlled before/fail и
проверка elapsed послеReady исправляют контракт; завершённый future повторно
не poll-ится, pending future по-прежнему drain-ится в bounded grace. Физическое
время remote completion неизвестно; Windows scheduling cause не установлена.
Root repaired backend268/0/1knownignored прошёл за77.54с; точечный regression
прошёл, включая ZERO/MAX budgets и no-repoll guards. Новый Windows head pending.

## 2026-10-31 — пара30: UA Read limits и native Async failure facts

Последний опубликованный9ba4db1 прошёл все workflow. Новый production UA Read
loop использует SDK MaxNodesPerRead и существующее bounded chunking; только
whole-service BadTooManyOperations делит запрос пополам, singleton завершает
ошибкой. Порядок, per-item status, max_age/timestamps и scoped revision checks
сохранены; timeout помечает сессию непригодной для дальнейшего I/O.
Original Gateway Read5 при server limit3 дал пять ошибок; исправленные O18/O19
live tests прошли, включая seeded stale chunk5→2 и BadNodeIdUnknown в позиции.
Root full backend:268passed/0failed/1knownignored за394.32с; native/mock54/54 и
source guards прошли. [Scope и пределы](testing/ua-read-limits-proof.md).
Это не полная проверка namespace/timeout/cardinality/reconnect или SDK type-loader.

[Test-only native Async facts](testing/native-sdk/async-facts.md) измеряет Good,
Uncertain, Bad samples и ReadDenied через существующий SDK slot/decoder.
Read-only snapshot отличает attempted/returned/item-known/matching callback,
не создавая нового owner. Synthetic display quality на failure не server fact.
Local54/54 и source checks прошли; новый i686 live gate включён в оба COM inputs,
actual execution/cleanup pending нового head. Production Async Unsupported.

SDK readiness/drain Engine research остаётся pinned к историческим source
receipts:9ba4db1 действительно matches WORK_BLOBS, текущие UA files уже другие.
Новые hashes не подставлялись; перенос требует отдельной приёмки. SDK ACK unit
candidate и остальные исторические измерения не становятся production adoption.
N4, namespace, remote/physical Windows/legal и иные открытые гейты сохранены.

## 2026-10-31 — пара29: DA2/DA3 routes и SDK Publish ACK results

Exact code `22a134866bdad3dfdc487156cb9613ba74c2238f` прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41204614557),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41204614566),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41204614561),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41204614562).
Оба COM inputs выполнили DA2 и DA3 probes со strict cleanup PASS: forced=selected
512/768, group connected1/started0, sample42 и nonzero timestamp. DA2 deltas
дляMAX/0/1234:1/1/0,1/0/1,1/0/1; DA3 —1/0/0 для каждого age.
Это local forced SDK route proof, не числовой age на сервере или physical DA2/3.
SDK ACK overlay отдельно принят как unit/source research, без production pin change.

Последний accepted exact `06dfc796e08cd9c533458306002f78d36de3b179`
прошёл9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41179520507),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41179520461),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41179520429),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41179520430).

Новые test-only DA2/DA3 probes используют тот же early-force SDK open и inactive
group, сохраняя production zero/default и DA1 ABI. DA2 проверяет Cache для
UINT32_MAX, Device для0 и1234; DA3 — syncMaxAge request kind для всех трёх ages.
Fixture counters измеряют вид запроса; числовой age на сервере не измерен.
Pinned SDK fragments со stubs проверяют forwarding; root runtime/mock54/54,
actual-source/stub route guards и before/after wrong-kind check прошли.
Два отдельных live gate выполнились в обоих COM inputs на22a; actual Win32
результат принят выше. [Scope](testing/native-sdk/version-routes.md); production Async Unsupported.

[SDK ACK result candidate](testing/ua-sdk-ack-results-audit.md) хранит bounded
latest summary и отдельный ACK-specific sticky flag; notifications/callback и
more_notifications сохраняются, status retry не добавлен. Guard commit означает
местное завершение владения, не server acceptance. Root fresh exact-source
counterfactual упал на ожидаемой проверке; fixed3/3, existing ACK guards2/2 и
recovery16/16 прошли. Runner аутентифицирует архив по Cargo.lock, сверяет все40
файлов, отклоняет symlinks/лишние файлы/пересечения путей и сохраняет старый log;
quick guards прошли. Это in-process SDK research, не wire/Windows/App acceptance.
SDK production pin/App не меняются; getter нельзя вызывать из SDK callback
или под backend identity lock. Namespace gate и остальные N4/external gates открыты.

## 2026-10-31 — пара28: Async Gateway fixture и namespace source audit

Точный code head `f787f43842756c58ab57beeb689e09ede9e7c920` прошёл9/9:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41178553269),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41178553338),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41178553274),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41178553268).
Новый Gateway Async fixture реально выполнен: SDK inputs1/1 за0.32с,
official-MIT1/1 за0.33с; обе strict fixture cleanup PASS. Это принятие
ограниченного test-only сценария, без production Async/N4 или namespace fix.

Предыдущий опубликованный exact `5eb9912bdafedf81deb034e9aa49219a73224b1f`
прошёл все9 jobs: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41177513731),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41177513818),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41177513808),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41177513730).
Это CI совместимости опубликованных research artifacts с неизменённым
production SDK/App, не повторный запуск SDK overlay стендов. Новый Gateway
fixture ниже требует своего следующего exact-head CI.

В test-only native режиме один arm связывает owner, Connect epoch, RequestId
и ItemKey с существующим SDK Async slot. Timeout даёт один Error/TimeoutRead;
последующий retire — cleanup, не повторный результат. Pending Disconnect и
закрытие канала завершают worker, сохраняя живой SDK lease в явном quarantine.
Другой Gateway в подготовленном live fixture читает, пока первая задача held;
следующая эпоха проверяется только после полного retirement прежней.
Allocated token не доказывает SDK/server admission; отдельный barrier подтверждает
вход SDK worker. Production Async остаётся Unsupported, нового owner нет.

Root actual-source/mock54/54, source/stub getter и Linux Rust typecheck нового
теста прошли. Agent no-default-features49/49 и три C++ source/stub guards прошли;
это не Win32 ABI/link/COM. Новый `sdk_async_gateway_live` precompile+nonzero-test
gate выполнился в обоих COM inputs на exact f787; actual результат принят выше;
[scope](testing/native-sdk/async-gateway-correlation.md).

[Namespace cache audit](testing/ua-sdk-namespace-cache-audit.md) принят только
по закреплённым SDK исходникам: SDK cache write предшествует adapter post-check.
Потенциальный NewSession interleaving не воспроизведён, candidate не проверен и
не включён в PR. Никакого namespace fix/runtime acceptance не заявлено.
N4/remote/physical Windows/legal и остальные UA/DA capability gates открыты.

## 2026-10-31 — 6c5349c: 9/9; SDK readiness/drain reviewed research

Точный `6c5349c87334860c52a8317f8fdc5e34a9568dd1` прошёл все 9 jobs:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41176472728),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41176472844),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41176472851),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41176472772).
Оба actual i686 COM inputs выполнили `sdk_async_values_live` (по 1/1): I4,
BOOL, Unicode BSTR, R8/BOOL/I8 и BSTR arrays, bounded oversize failure с raw
facts; strict fixture cleanup прошла. Остальные native gates также прошли.
Это test-only single-slot probe, не production Async, не все типы/версии/remote.
Unknown-admission exception проверен actual-source моделью, не SDK crash.

Принят отдельный исследовательский SDK readiness/racefix/drain packet:
[proof](testing/ua-sdk-readiness-drain-proof.md). Измерены SDK recovery16/16,
ACK Drop/incarnation2/2, scope predicate1/1, fresh Engine/Gateway15.45с и
instrumented SDK-observed Closed/Complete30.93с. Один SDK guard сохраняется
между фазами; metadata-ready ACK → bounded SDK replay/drain → Reconciled →
один snapshot53.5 → push54.5; старое52.5 встречает закрытый gate, history unknown
сохраняется. Это ReactivatedSession с одной subscription, disposable patches,
без production SDK pin/App change. Отдельный watch может увидеть failure, затем
Cancelled до terminal stream delivery; глобальная exactly-once гарантия не дана.

Открыты NewSession namespace-cache race, stale Connect/late ACK/loss-during-drain
wire cases, multi-subscription, mapped Transfer, secure interleavings, общий
порядок будущего Push/Read и per-ACK statuses. Production Async/default DA/N4,
remote/physical Windows/legal gates не закрыты. Следующая независимая пара:
SDK-owned namespace-cache scope и test-only Async Gateway correlation.

## 2026-10-31 — 81feb138:9/9; shared generic Async probe prepared

Точный81feb13831c1d1f4707db3f0c41139d09cdd436f прошёл
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41171347759),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41171347707),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41171347718) и
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41171347736).
Оба actual i686 COM inputs прошли mixed SDK S_FALSE/Gateway per-key facts,
async A held/B progress, genuine old callback88→Remove/re-add→new99, Engine
subscription+one-shot/no hidden Sync Poll и forced DA1 inactive Cache/Device.
Для DA1 forced=selected=257, group connected1/started0, cache001c/device00c0,
финальные counters2/1: initial cache baseline1, проверялись отдельные дельты.
Все fixture cleanup прошли. Это selected local SDK route, не physical DA1/remote.
CEC original failing stage по старым неполным логам не установлена; новый
правильный initial-connect setup теперь реально прошёл обе matrix.

Следующий N2 срез расширяет один общий test-only I4 Async slot до bounded
ReadOutcome+payload с существующим Sync codec/Rust decoder. I4 ABI сохранён,
нового worker/transaction owner нет. Только actual SDK-return присваивает submit
facts; неизвестный per-item output не превращается в начальный E_FAIL и не
разрешает ранний retire. Если asyncRead начался и бросил без return, admission
неизвестен: caller получает adapter error один раз, lease остаётся до callback,
поздний retire только cleanup ACK. Queued abort до вызова остаётся retirable.
Это source-modeled fault с deterministic before/after, не измеренный SDK crash.
Root Rust mock stand53/53 и actual-source C++ guards прошли; generic I4/BOOL/
Unicode/BSTR/arrays/oversize fixture на Win32 ещё pending. Production Async,
default DA и SDK pins не включены/не изменены; indefinite quarantine остаётся.

SDK readiness candidate всё ещё private до свежей проверки исправлений clock
под write-lock, атомарного timeout, unpolled cancellation guard, once-only
Cancelled и ACK/Closed/fairness. App handoff/drain отдельно не принят; ранний
Read53.5 перед replay52.5 не является latest-row ordering proof. Остальные N4,
remote/other-server, physical Windows и legal gates открыты.

## 2026-10-31 — cec1c60: DA1 setup stop; exact runtime cause not yet known

SDK4/4, package1 и App2 прошли: cec итого7success/2failure. Оба COM inputs остановились на новом
--live-da1-inactive до Rust integration gates: session_open прошёл, затем
cache/device facts и counters остались0, probe exit62. Server/proxy cleanup
прошла; четырём новым Rust gates этот run результата не дал. App2 позже завершился success. Последний полный accepted head —94773fa,9/9.

Pinned source показывает: forceOPCVersion setter допустим online, но выбранные
server interfaces/версия определяются при server connect. Прежний helper менял
flag после connect, переоткрывая только группу. Новая shared session_open_impl
сохраняет production wrapper false; test-only DA1 open ставит force до первого
server connect и сразу создаёт inactive group. Проверяются forced/selected DA1,
state после Add и прежние quality/cache/device route deltas. Bounded stage logs
показывают HRESULT, выбранную версию, каждый Add/Read. Это исправление доказанной
source-предпосылки; точную стадию cec failure ещё не устанавливает и Win32 repair
пока не принят. Linux actual-source/stub guards и runtime52/52 прошли.

DA1 gate перенесён в конец. Все18 independent live steps выполняются после
отдельного test failure, если SDK bridge успешно собран; continue-on-error не
добавлен и любой failure оставляет job красным. Новые проверки не скрываются
за ранним DA1 отказом. SDK readiness candidate остаётся private под review:
исправляются clock-before-lock deadline, unpolled future cancellation и
одновременные ACK/Closed; production pin/default/Async не изменены.

## 2026-10-31 — принят94773fa; готовится следующий пакет22–24

Точный94773fac64bb925a32cae0d21ca914279f111002 прошёл9/9 jobs:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41167897508),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41167897557),
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41167897473),
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41167897486).
Оба COM inputs реально выполнили primitive-array read/write/readback и manager
Busy→retire→finish (по1/1) со строгой cleanup. Packaged CLI read и cleanup PASS;
Actions artifact13030341571,7079687bytes, reported SHA256
`c450ed00c8e581efca0deacc2a6aca362fcfc9f760b8f54b046fcf6144b3e095`.

Следующий code отдельно добавляет SDK base-destruction retirement correction,
async two-session isolation, genuine held callback через Remove/re-add и O23
Engine subscription/one-shot Sync read. Новый fixture public SDK creator считает
все target syncCache/syncDevice/syncMaxAge до cache/device dispatch; отдельный
счётчик различает device I/O и server cyclic refresh. Нельзя доказывать отсутствие
client Poll одним счётчиком cyclic device reads. Оба новых SDK cache refs явно
освобождаются после entry.stop. Все4 live tests (включая A09) подключены к обоим COM inputs;
root runtime stand52/52 и6 actual-source C++ stub checks прошли. Их настоящий
Win32 compile/callback/cleanup результат ещё pending; source mocks его не заменяют.

UA: secure public TransferSubscriptions between distinct Sessions вернул exact
Good, сохранил server subscription и client handle: A45.5→B raw46.5, A не получил
46.5 в наблюдаемую1s. Targeted1/1 19.69s, fresh runner1/1 8.14s. Destination SDK
item map не перенесена, raw observer не объявлен mapped callback. Stock SDK token
renewal с публичным server cap5000ms и verified Basic256Sha256/SignAndEncrypt
показал один socket/channel2, token1→2, тот же remote Session/subscription/item,
push и fresh Read54.5, без наблюдаемого Lost:1/1 14.61s + fresh1/1 15.74s.
Это не repeated renewals, recovery-during-renewal, history или GUI proof.

[Native ledger](testing/native-sdk/acceptance-ledger.md) и
[UA ledger](testing/ua-sdk-acceptance-ledger.md) отделяют source/unit/live/research.
Production Async/default/pins не изменены. Пара25: actual A09 item/quality failures
и bounded SDK-owned identity-ready replay handoff; внешние remote/legal/N4 гейты
остаются открытыми.

## 2026-10-31 — isolation, secure reconnect и порядок SDK retirement

Следующий после94773fa пакет подготовил `sdk_async_isolation_live`: пока реальный
SDK task A удерживается барьером, независимый Gateway B должен выполнить Fresh
Read и shutdown; manager остаётся Busy до retirement A. Root повторил actual
Rust source/mock stand51/51. Новая проверка подключена к обоим COM inputs с
precompile/nonzero guard; её Windows результат ещё pending.

Root review выявил ошибку test-only retirement: derived destructor сообщал
async_task_done до SOCltTask base destructor, который освобождает SDK group ref.
Теперь private first base сигнализирует после SDK base и item release. Exact
pinned SDK destructor + actual adapter class проверены на controlled C++ stand:
старый код FAIL, исправленный PASS для executed и queued-removal branches.
SDK refcount/delete/lifecycle не заменены. Проверка pinned blob добавлена в CI;
SDK queue lock/worker shutdown не объявлены ограниченными по абсолютному времени.

Secure SDK research1/1 38.06s и fresh runner1/1 42.45s: неизвестный fixture cert
реально отвергнут; после явного переноса именно его в test trust store, с SDK
verification включённой, установлен Basic256Sha256/SignAndEncrypt. Read1.0 и
initial callback прошли; после opaque TCP cut наблюдались Lost1→NewSession2,
fresh Read53.5 и sticky unknown. Typed replay watch на NewSession остался None:
этот gap не переименован в successful replay. Production pin не изменён; Transfer,
renewal и GUI/history этим не доказаны. См. [secure proof](testing/ua-sdk-secure-reconnect-proof.md)
и [native ledger](testing/native-sdk/acceptance-ledger.md).

94773fa завершил все9 jobs: SDK4, App2, COM2 и package1. Оба COM inputs
реально прошли primitive arrays и manager lease с cleanup. Новый private порядок destruction,
SDK async isolation и secure research не названы принятыми Windows по тому run.
Пара23 проверяет A08 callback interleaving и SDK TransferSubscriptions.

## 2026-10-31 — b94303f: все 9 jobs; следующий SDK packet

Точный опубликованный `b94303fa0c2e6c43e46787bea08805935049b068` прошёл
[App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41165883248),
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41165883316),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41165883270) и
[package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41165883409).
Оба COM inputs прошли actual SDK I4 callback и bounded-codec failure facts.
Упакованный nohook x86 CLI прочитал42; строгая COM cleanup прошла.
Скачанный artifact13029128702 имеет SHA256
`93ac804372c92ed6b5a1080e7f90a388d3c7910b0a58988fe492a0eb201b9f2c`, совпадающий
с Actions digest. Проверенный Windows notice-manifest:183 packages,94 texts,
295875bytes,missing0. Разница21bytes с Linux inventory295854 — CRLF в общем
workspace LICENSE:1077 против1098bytes, нормализованный текст совпадает.
Manifest ссылается на PR merge commit3869df3, построенный для headb94303f.
Это dependency superset, не PE link-set или юридическое разрешение.

Новый пакет отдельно проверяет test-only native Async lifetime: SDK task/item/group
и Session/SharedHost удерживаются после timeout; поздняя retirement — cleanup ACK,
не второе значение. Session нельзя вынуть через mutable accessor при pending.
Matching empty failed-master callback завершает request без выдуманных sample facts.
Реальный manager-backed fixture требует Busy до retirement и успешный finish после;
manager не хранит JoinHandle, поэтому это не независимое наблюдение thread join.
Drop pending lease намеренно карантинирует ownership без срока; production Async
остаётся Unsupported. Windows lifetime/array gates ещё не приняты этим baseline.

Source audit подтвердил, что fixed-width R8/BOOL/I8/UI8 arrays уже реализованы:
новый runtime fix только отвергает noncanonical VARIANT_BOOL bytes до SDK dispatch.
Новые fixture tests проверяют точные read/write/readback, 64-bit extrema и >2^53,
readonly и invalid-conversion rejection. BSTR/nested/multidimensional coverage
этим не заявлена. Оба новых Rust integration tests подключены к обоим COM inputs
с precompile вне fixture и nonzero-test guard. Root Linux all-target check6packages passed6.74s; Linux mock runtime stand50/50 и
оба actual-source C++ stub regressions прошли; это не Win32 execution.

UA research: real SDK fault probes измерили Deadline+late response rejection,
transport-cut cancellation и потерю intermediate watch state; isolated SDK sticky
uncertainty переживает последующие значения. Real Engine/Gateway probe показал:
replay52.5 дошёл до закрытого identity gate, Engine его не принял; после Reconciled
ровно один RecoverySnapshot53.5, затем push54.5 с сохранением unknown history.
Это Engine consumer, не GUI; old in-flight Read cancellation отдельно не измерена.
SDK failure-visibility gate: реальный None-wire seq2→72 дал SequenceUncertain,
Republish0, последующий callback68.25 и sticky unknown. Guard-only counterfactual
дал ожидаемый FAIL (MessageNotAvailable вместо SequenceUncertain); fresh runner
повторил FAIL17.90s и PASS13.90s. Это SDK watch, текущий adapter не экспортирует
этот typed outcome отдельным product event. См.
[failure visibility](testing/ua-sdk-republish-wide-gap-proof.md).
Production Cargo pin, registry и App gate не изменены. Исследовательские patches
не закрывают secure/Transfer/full-history, remote/other-server, physical Windows,
legal или N4 gates. Подробности: [lease](testing/native-sdk/async-session-lease.md),
[faults](testing/ua-sdk-republish-fault-proof.md),
[Engine boundary](testing/ua-sdk-replay-engine-proof.md).

## 2026-10-31 — 77d8a42: 7/9 jobs; portable fixture and prepared recovery repairs

SDK4 (41163828310), COM2 (41163828217) and Windows App (41163828213) passed.
Package stopped at the notice-test root alias comparison; collector source and
its profile hashes remain unchanged. The fixture now resolves the Cargo.toml
parent before controlled case-entry enumeration and asserts injection happened.
An alias/.. baseline reproduced the exact missing-ValueError failure; repaired
notice14/14, package8/8, inventory4/4 and profile19/19 passed locally.

Linux backend passed264 with one failure and one known ignored probe: metadata
restart did not see Reconnected. A controlled witness kept the replacement
offline until real SDK Stopped, proving that delayed startup can exhaust the
three-attempt retry budget; this does not prove the particular CI failure cause.
The test now builds the replacement server/RSA before the outage and binds the
original port only after observed Lost. Current-nonce/reconnect-revision and
Double/RW metadata assertions remain strict; bounded transition diagnostics are
retained. New full real-source backend265/265 passed, plus the one explicitly
ignored timing-sensitive notification probe (79.98s). Windows exact repair head
still pending. No production behavior or SDK pin changed by these test repairs.


## 2026-10-31 — 08a105d: App2/COM2/source2 success; test-stand repairs

Exact head 08a105da5794b15cd277af84b76d858abbebe6d5 completed all9jobs:6success,
3failure. App Linux/Windows41162662263 and both COM matrix41162662199 passed.
Actual SDK async I4 callback fixture PASS in both variants, followed by strict
cleanup; actual LargeInts SDK success plus bounded codec failure retained typed
HRESULT/quality/FILETIME/VT in both variants (1/1 each). Production Async stays
unsupported: submit/lifetime/full shapes are separate gates. Source probes2
passed. Both core jobs compiled/passed C++ before failing the isolated Rust ABI
stand: new test referenced backend-only model/scalar modules. Runtime FFI test
now asserts raw facts independently; mapper regression remains in scalar tests.
Locally reproduced two E0433 before; rust-stand5/5 and mapper1/1 passed after.

Package stopped before building at a test fixture that created LICENSE/license
as distinct physical files. Windows overwrites one. The repaired fixture uses
one real file and controlled duplicate-name enumeration; production collector
and ambiguity guard unchanged. Windows-like baseline failed; repaired collector
13/13, Windows-like2/2, packager8/8 passed, disabled guard still fails.
These are narrow test repairs; new exact-head CI 9/9. The prior adbd315
package/read/cleanup result is not a claim that 08 packaged the new notices.


## 2026-10-31 — опубликованный baseline9/9; следующий пакет R2/N2/N1

`adbd315` прошёл все9jobs, включая реальный запуск упакованного x86 CLI и
строгую COM cleanup. Следующий private packet добавляет scoped SDK recovery,
per-key UserAccessLevel/type metadata, sequence/Overflow facts, GUI/CLI requested
vs revised, DA failure facts и проверенные Cargo notice texts. Измерения и
ограничения: [packet evidence](testing/packet-2026-10-31.md). Native Async
production по-прежнему Unsupported; library patches остаются research.
N4/remote/physical Windows/legal gates не закрыты. Новый CI exact packet pending.


Режим продолжения по поручению владельца: все оставшиеся задачи выполнять
парами Terra High; [очередь и зависимости](remaining-work.md).

## 2026-10-31 — be960ff: App2/SDK4 success; два native регресса исправляются

Измеренный [App CI](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41155211535)
наbe960ff прошёл Linux и Windows, включая весь GUI suite, P3/P4 actual
counterfactual и8PNG. [SDK CI](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41155211445)
прошёл4/4. Root и первоначальный UI исполнитель лично просмотрели все8 локальных
PNG того же code: P4RU/EN/ZH, Light confirmation, T08, P2, P3, P5; блокирующих
layout проблем не нашли. T08 Source/Server/Received различимы, порядок остаётся
Unknown без clock attestation. Это не physical Windows IME/layout proof.

[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41155211450) выполнил
первый actual cross-process Read/Write с PASS, но server cleanup завершился
0xC0000005 в обоих variants. Новый device_read_count_cache оставался global SDK
reference после exitSOCmn, в отличие от exception_count_cache; добавлен release
после entry.stop до terminate/common-exit. Строгий launcher exit gate сохранён;
новый Win32 результат ожидается, единственная причина AV пока не объявлена.

[Preview](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41155211495)
реально собрал clean nohook bridge и x86 release CLI, затем остановился на
reverse SDK patch verification. Новая LF/CRLF regression на disposable Git
fixture воспроизвела отказ исходного packager; нормализация patch bytes при
stdin reverse + eol=lf для *.patch дала7/7 passes. Patched SDK blob hashes и
untracked-file checks сохранены. Bundle/packaged executable read не приняты,
так как до них этот job не дошёл. Исправления отправляются отдельно от ещё
частной UA recovery/Async ветки; весь be head не green (6/9jobs success).

## 2026-10-31 — пары07–12: локальные реальные проверки и подготовка Windows

Текущий интегрированный code `77869bd` ещё не назван Windows-green.
Восстановлены Cargo sources; последующие проверки используют настоящий SDK0.19,
не прежние stubs. Измерено на Linux: весь App integration suite прошёл,
включая ui_interactions257/257 (один отдельный Windows-only ignored), table21/21,
theme19/19 и PKI isolation. P4 targeted19/19; реальные counterfactual runners
отключили только guards, получили2/2 ожидаемых assertion failures дляP4 и1/1
дляP3, восстановили точные файлы и получили2/2 и1/1 passes. PNG ещё требуют
рендеринга/личного просмотра; этим они не заменены.

Новые реальные Cargo проверки отдельных согласованных деревьев: Engine88/88,
App264/264, CLI18/18; CLI sample live2/2, backend239/239 ранее прошли на том же
неизменённом backend code. Native Rust adapter44/44 с mock ABI прошёл; это не
Windows COM. Уточнение прежней диагностики: на опубликованном47e6558 actual
Windows PKI isolation1/1 прошёл за6.41с ([App run](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41148984434)).
SDK4/4 и COM2/2 также success ([SDK](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41148984433),
[COM](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41148984417)); App целиком
не green из-за трёхP4 тестов, исправленных и проверенных локально после этого.

Пара10: общий typed payload validator до dispatch (policy1MiB UTF-8/bytes,
depth32, nodes/children65536) сохраняет приоритет unavailable/epoch/registration.
GUI/CLI сообщают отказ без исходного payload. P3 защищает numeric/checkbox IME,
обычный ввод/commit/pointer сохранён; integer drag speed1 вместо0.25 — осознанная
UI policy для работающего keyboard step, float speed не менялся. Инвентарь P5:
[локальные компоненты](reports/p3-p5-followup.md). Physical Windows IME/layouts
и native accessibility отдельно открыты.

G-R2 regression исправлен: pending Disconnect с connection_id=None больше не
планирует Read;6 старых Connected fixtures получили действительную epoch.
Drop теперь завершает pending/reserved/in-flight read needs через прежний
cancel_reads; explicit shutdown→Drop не дублирует terminal (2 actual tests).
S11 fairness: ожидающий due strong Read имеет приоритет перед новым Browse;
существующая GUI AddChildren queue сохраняет исходный item/epoch и ждёт без
pop/loss/busy-spin. Typed Deferred отделён от failure, CLI получает явный отказ
до RequestId. Периодический Poll не запрещает Browse навсегда.

[Матрица](testing/read-matrix-results.md): измерены все128D (104 dispatch/24 no-read).
128G не объявлены128 одновременно достижимыми состояниями:8 actual combinations,
остальные120 — настоящие ранние guards/недоступная FreshSource. Есть реальные
old-epoch/Remove/coalescing/fairness/Drop проверки, не копия формулы CSV.

Следующая пара backend reviewed privately: UA SDK stream recovery/reconciliation,
namespace/type invalidation и shared bounded URI identity;3 sample recovery
сценария прошли на отдельном дереве. Строгий первый43.5 после ReactivatedSession
реально не доставлен, поздний44.5 доставлен; это известный незакрытый SDK/history
gap, не green за счёт ignored. Engine/UI/CLI consumers и защита Browse/metadata
после NewSession интегрируются отдельно. Native Async пока только fail-closed
selector и test-only SDK prototype, actual i686 proof pending; product capability
не включена. N1 nohook package, Windows Device/readback, source/license closure,
remote/other-server и N4 production gates остаются открыты до своих доказательств.

## 2026-10-31 — пары07/08 подготовлены, интеграция09

На `cb3da7d` SDK4/4 и COM2/2 прошли: [SDK](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41146777682),
[COM](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41146777679).
[App](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41146777690) обеих платформ
прошёл build/shared/library (252 GUI library tests каждый), но остановился на
двух query-by-exact-label assertions в keyboard_header_footer. egui0.37 включает
shortcut_text в accessible label кнопки; проверки переведены на contains,
сохранены Enter→palette, Tab→close и проверка отображаемого Ctrl+P. Исправление
`47e6558` опубликовано отдельно, новый CI ожидается. Это не green всего head;
P4 actual counterfactual/PNG и PKI test пока не объявлены принятыми.

Пара07 code reviewed: E02 InitialPush отдаётся только после успешной Add,
GUI хранит один pending push без преждевременного Good; terminal metadata
потребляют GUI/CLI через bounded latest buffer без I/O в sink. CLI single JSON
дополняется read_observations после shutdown; старые data/readback поля остаются.
6 targeted real-Engine/mock tests и2 buffer tests прошли; GUI/CLI реальные tests
ожидают CI. Drop без explicit shutdown и отдельные coalesced predispatch Write IDs
не закрыты этим срезом.

N1 code reviewed: official MIT OPC inputs предпочтительны, probes выключены
по умолчанию, legacy OPC headers только явный test control. Packager проверяет
pinned patched SDK, x86 PE, no-test-hook symbols, Cargo active features и
reachable license inventory, clean include trace и CLI link map. Disabled
features в --check-cfg не считаются включёнными. 7 packaging и4 license guard
теста прошли локально. Новый Windows job должен собрать чистый bridge/CLI,
упаковать notices/receipts/evidence и прочитать42 именно упакованным executable.
Это инженерный private preview, не полная license/distribution clearance.

Пара08 code reviewed: ValueTimes разносит UA source/server, DA timestamp,
received_at и origin. SourceClockId даётся только при реальном attestation;
SDK его не предоставляет, поэтому production ordering остаётся Unknown.
TimeSelection сравнивает Good только для того же известного clock/type;
5с неоднозначности отсчитываются с первого отклонённого older, equal conflict
и Bad не скрываются. 5 policy tests и Engine propagation stand прошли;
новые UI tooltip, CLI mapping и sample-UA timestamps ещё ожидают полного CI.

Native DA ReadFresh использует готовый SDK maxAge0/Device, ReadCached — Cache;
fixture DeviceReadCount различает реальные device calls. 43 native mock tests,
legacy route и launcher checks прошли; actual Win32 Device/readback test
pending. Пара09 интегрирует capabilities/Engine permit/readback/time mapping
и готовит CI07/08. Production DA по-прежнему legacy; N4, remote/other-server,
реальные UAC/IME и legal gates остаются открытыми.

## 2026-10-31 — пара05:7/8jobs; пара06 подготовлена

Head `df2bf1d55d35a38d0156894099436b1e1e4449a4`:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41143031194) и
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41143031277) success.
[App41143031202](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41143031202):
Linux success, Windows integration failure в test_isolation: private PKI own
не появился за30с после auto-search. Windows build, shared/CLI, library и
остальные предыдущие шаги прошли. Product PKI wrong-path/root cause этим не
установлены. Test driver теперь явно отправляет один loopback discovery через
App вместо автоматического mDNS/LDS/adapter поиска; isolation assertions и30с
сохранены. Новый Windows результат этой проверки pending.

N2L10 реально прошёл в обоих native variants: post-syncWrite exception дал
Unknown/DaService(0x8000ffff), fixture count1, read-back77, reconnectcount1,
no retry и cleanup. Official-MIT test duration0.11с. Installed Cargo client
VCS guard прошёл, поэтому audited9ad28fc подтверждён фактическим0.19 crate.
Migration file-I/O/App tests прошли Linux и Windows library; весь head не green.

Пара06 reviewed: Engine выдаёт per-key terminal result через PendingRequest и
opt-in синхронный sink, без очереди. Missing/Bad/Uncertain/service error/timeout/
cancellation/dispatch failure различаются, covered purposes отделены от новых
needs после dispatch. 14 новых real-Engine/mock-Gateway targeted tests прошли;
это не полный workspace suite. Initial push/E02, GUI/CLI sink integration и
Drop без explicit shutdown ещё не покрыты этим API; одинаковые needs до dispatch
coalesced, без отдельных Write IDs. Пара07 выполняет frontend/E02 integration.

P4: Mod+P, typed arbitrary Browse с anchor только после correlated success,
Write через существующую форму/confirmation, session+epoch recheck. Добавлены
2 stale-form/Yes regressions и counterfactual runner (guards off→2 assertion
failures, restore→2passes), плюс actual UI tests. Local3 real-actions/mock tests,
locale3-языка и2 runner selftests прошли; GUI/actual counterfactual pendingCI.
Подготовлен Linux wgpu render4PNG (DarkRU/EN/ZH Browse, LightRU Write confirm),
log/artifact capture; PNG ещё не созданы и не просмотрены, P4 пока не принят.

Во время работы среда очистила старый scratch Git/toolchain. Опубликованный
snapshot восстановлен в текущем каталоге с точным tree89b4ebaf и362 blob SHA;
private06code и изменения07 сохранены, remote/main не переписывались. Rust1.99.1
доступен в текущем runtime, утраченный dependency cache не выдаётся за сборку.
Пара07 также готовит preferred official-MIT/no-test-hooks private CLI bundle;
новый Windows build/package и release/license/N4 gates остаются открытыми.

## 2026-10-31 — пары03/04 приняты на `690a830`, пара05 подготовлена

Head `690a830761b2ce9b33d58ffa58edb44873606106` прошёл все8jobs:
[SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41141220207),
[COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41141220142),
[приложение Linux/Windows2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41141220265).
Два native matrix варианта sdk/official-mit прошли Gateway3/3 каждый,
isolation, pending shutdown и N2L09 host reuse. MIT fixture trace содержал14,
bridge/core trace11 требуемых generated paths без старого SDK OPC каталога.
Pinned8 inputs реально staged, MIDL и SDK baseline/patched lifecycle и
callback→Rust regression прошли. Это измеренный build/local fixture proof,
не полный release/license closure и не remote DA.

Новые обычные sample-UA tests прошли: фактический wire maxAge1234/0,
requested publishing1000/revised2000 и SDK item facts. Все8jobs прошли;
это относится к данному head, не к следующим новым функциям.

Пара05 reviewed/integrated privately: migration persisted recent_endpoints
из legacy None в явныеUA Subscription/FreshSource/readback=false и
DA Poll/Sync/Cache/readback=false; checked interval, atomic persist/retry,
точные RU/EN/ZH warning/status и блокировка исходного файла при invalid.
3 pure real-file migration tests и production locale compile прошли;
3 file-I/O и2App tests ожидают CI. last_* строки не называются migrated.
N2L10 добавляет test-only исключение после фактического SDK syncWrite,
fixture write counter и strict Unknown/E_UNEXPECTED/no retry/cleanup test.
42 mock-ABI tests прошли, Win32 новых C++/live ещё не измерен.

Parent source audit уточнил locked UA SDK ownership:
[проверка0.19](testing/ua-sdk-0.19-recovery-audit.md). Installed-crate VCS guard
и его временный regression добавлены, реальная identity проверка pendingCI.
Тонкое наблюдение SDK event stream/reconciliation/replay остаётся открытым.
Пара06 выполняет per-key Read terminals и полный срез P4 palette/epoch guards.
Ниже сохранена история отдельных состояний.

## 2026-10-31 — пара 04 интегрирована, новый runtime CI ожидается

Два отдельных commits добавляют SDK negotiated snapshot и N2L09 host reuse.
UA backend получает publishing/lifetime/keepalive и per-item sampling/queue
из закреплённого SDK state, отдельно от accepted requested values, с Connect
origin. Engine хранит факты текущей эпохи, grace использует revised interval
ключа, CacheAllowed Subscription initial — минимум известных валидных
интервалов пачки. Refresh/readback доминируют maxAge0; unknown/invalid также
не разрешает cached read. Scheduling принимает1..3600000мс (политика OPCLook,
не протокольный максимум), lifetime ratio проверяется checked. Raw normalized
SDK facts сохраняются и при invalid; initial grace использует configured
fallback, не выдавая его за revised. Sampling -1 — SDK sentinel, не миллисекунды;
wire f64 до нормализации SDK недоступен. UI projection/полная item validity и
recovery-driven обновление facts ещё открыты. 4 negotiated/O08 stand tests и
2 cache-permit повтора прошли; sample1000→2000 compile/live ожидает CI.

N2L09 проверяет новый Gateway после bounded shutdown старого с pending Write:
тот же живой SharedCore, B I/O до release, Busy SDK, затем один Accepted reply
и cleanup. Feature native-da-test-hooks добавляет bounded наблюдение host
acquisitions; pointer наружу не передаётся. 41 mock-ABI stand tests с feature
и compile-only test shim прошли; новый strict Win32/live test ожидает CI.
CI следующего head объединяет принятые code commits пар03/04 без отмены
проверок предыдущего head. Пара05 выполняет migration старых профилей и
исключение Write task N2L10; production DA по-прежнему legacy.

## 2026-10-31 — пара 02 native gates прошли; пара 03 подготовлена

Head `70357117b8ba6ed128ee0c37a76bac9d71fac009`:
[SDK 41139819035](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41139819035)
прошёл 3/3 jobs; [COM 41139819114](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41139819114)
прошёл, включая новый sdk_pending_shutdown_live. Измерено: shutdown DA TimedOut,
UA Joined за 5.003833 с; до release SDK Busy, после release один Accepted Write
и final SDK cleanup. Test duration 5.21 с. Полный clean SDK inventory271 также
прошёл до patch. App Linux/Windows [41139818993](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41139818993)
также прошёл2/2: все6 jobs этого exact head зелёные.

Пара 03: UA Poll CacheAllowed теперь передаёт SDK maxAge=requested poll interval.
Engine сам создаёт ReadCached лишь из действительного permit; direct Read,
Refresh и read-back остаются maxAge0, включая mixed batch. Subscription initial
сохраняет более строгий0, пока revised publishing interval недоступен; полная
семантика effective interval ещё открыта. Четыре теста реального Engine через
path-stand прошли; новый sample-UA wire1234/0 test ожидает compile/live CI.
Native real-file/mock-ABI stand на интегрированном коде прошёл41/41.

N1 MIT candidate: отдельный opt-in CMake path генерирует headers/IID/proxy
из8 immutable official MIT-labelled inputs. Старые SDK OPC includes/IID в этом
варианте исключены. Подготовлена CI matrix sdk/official-mit с retained include/
link logs, trace guard и live COM suite; старый путь остаётся default. Локально
прошли12 Python tests (3staging+2generation+3trace+4inventory). Реальные MIDL,
Win32 compile/trace/link/live этого пути ещё не измерены; полного license/release
closure нет. Пара04 выполняет negotiated UA facts и host reuse при pending I/O.

## 2026-10-31 — пара 01 принята на `36fa668`, пара 02 ожидает CI

На `36fa668a4b5777cbf751ee4eee866e9c1151518a` успешно завершились все
6 jobs: [SDK — 3](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41137831955),
[COM — 1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41137831873),
[приложение Linux/Windows x86 — 2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41137831806).
Strict Gateway прошёл 3/3 отдельных процесса, каждый с RUNNING → FAILED →
RUNNING verdict. Двухсессионный live gate прошёл: B прочитал 42, записал 77 и
прочитал 77, пока device-write A ожидал release; затем A завершился и cleanup
прошёл. Измеренное время isolation test — 0.31 с. Это локальный SDK fixture.

Пара 02 добавляет отдельный strict pending-write shutdown test: ожидаются
ограниченный shutdown, Busy SDK до release, один terminal write reply и
финальное освобождение SDK после release. Он включён в Win32 COM CI;
реальный результат этого нового сценария пока не измерен. Локально прошли
41 mock-stand тест, launcher и compile-only проверка файла со stub Gateway.
N1.LICENSE добавляет pinned inventory, profile guard и notices: 4 локальных
теста checker прошли. Проверка полного SDK checkout включена в CI до patch.
Grant точных старых OPC Foundation copies, configured include/link trace и
release notices остаются открытыми; inventory не является legal clearance.

Следующая пара 03 выполняется изолированно: UA CacheAllowed/maxAge и
официальные MIT OPC Core build inputs. Production DA остаётся legacy;
N1/N3/N4 не объявляются полностью завершёнными. Ниже — история состояний.

## 2026-10-31 — начальное состояние fixture для N2.TEST (CI ожидается)

COM run [41136545085](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41136545085)
на `a004b226` измерил NOCONFIG=3 в первом Test. Native verdict корректно дал
DaNotReady, strict Gateway остановился: 0/1 выполненных процессов, следующие
два и isolation не запускались. SDK client/C ABI/Rust owner прошли, cleanup
после ошибки прошёл. Fixture после успешного start теперь явно задаёт Running
через SDK API до ready-файла; backend/assertions не ослаблены. Новый Win32/live
результат пока не измерен. SDK jobs этого старого head прошли; app результат
фиксировать отдельно, не выводить его из COM failure.

## 2026-10-31 — N2.TEST и N3.ISOLATION (Win32/live CI ожидается)

Две отдельные задачи интегрированы в native preview. Test активной DA-сессии
использует public status API Softing на worker SDK и общий D6 mapper. Только
RUNNING даёт DaStateOk; прочие/неизвестные состояния и native failure дают
коррелированную Test-ошибку. Negative HRESULT сохраняется в detail как hex;
успешный raw HRESULT общий Event не хранит. Zero-initialized output превращает
отсутствующий SDK status в unknown 0. Windows live fixture должен проверить
RUNNING → FAILED → RUNNING через SDK ServerState; mock ABI этого не заменяет.

N3.ISOLATION добавляет test-only SDK device-write barrier: сервер подтверждает
приход A, B выполняет Read/Write/Read-back до освобождения A, затем обе сессии
и Gateway/SDK завершаются, launcher проверяет server/proxy cleanup. Barrier
ограничен 60 с, ошибки/assertions освобождают его; три проверки assert-unset
не сбрасывают событие. Новый live gate пока не измерен, это не remote proof.

Локально агенты измерили 41 mock-ABI stand test и две launcher test functions
с success/failure subcases, fmt и diff-check. Exact Windows SDK build, Test
сценарий и межсессионная изоляция требуют CI нового кода. Production DA
остаётся legacy, N2/N3/N4 не объявляются полностью закрытыми.

## 2026-10-31 — N3 локальная приёмка native preview на `46339cc`

Проверенный код: `46339ccf0bb46fb15ef4ab4fcc4cbfaa5baba0b7`. Все шесть
CI jobs завершены успешно: [SDK — 3 jobs](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41124600706),
[COM — 1 job](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41124600770),
[приложение Linux и Windows x86 — 2 jobs](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41124600679).
Windows прошёл fmt, сборки, изолированные COM/VARIANT, shared/CLI, библиотечные
и интеграционные тесты, net helper и диагностический UA loopback. Отдельные
внешние live tests остаются ignored; успешный job не означает их выполнение.

Реальный Win32 SDK barrier probe воспроизвёл уничтожение временного context
на worker и self-wait старого порядка; общий EphemeralContext завершил worker
и уничтожил context на caller. SDK callback → C ABI → Rust mapping прошёл;
его stand завершил 4 теста. Строгий Gateway прошёл 3/3 отдельных процесса
(измерено: 0.89, 0.89, 0.85 с) с новым сервером и cleanup. Сценарий включает
Discover/Browse, Unicode ID и BSTR, scalar/array read-write-readback,
reconnect, subscription и registration guards.

Это измеренный локальный SDK-server preview, не завершение N2/N3/N4.
Три успешных процесса не доказывают отсутствие всех гонок или единственную
причину прежнего AV. Production DA остаётся legacy. Далее по R00/R03/R09:
проверить remote/другой сервер, late callback и failure/timeout teardown,
изоляцию сессий и license closure; затем решать N4. Настоящая запись
документирует указанный code head; последующий documentation-only commit
не является новым измерением runtime. Ниже сохранена история этапов.

## 2026-10-31 — N3 SDK временный worker ownership (Windows CI ожидается)

Pinned SDK source: `SOCltTask` держит ссылку на element до destructor, но
worker сигнализирует completion до release своей task-ссылки. Временный
resolve/discover context мог быть уничтожен на собственном worker и ждать
самого себя; прежний direct `SODaCComServerDefault` дополнительно не получал
обязательный `initClt`, оставляя COM shutdown sink неинициализированным.
Оба вызова теперь используют общий scoped `SOCltServer` как готовый SDK task
worker; caller удерживает его до штатного SDK shutdown/join. Он не добавляет
OPC или COM data-plane. Реальный SDK barrier probe сравнивает unguarded
interleaving в отдельном watchdog-процессе с guarded cleanup и проверяет поток
destructor; Win32 build и запуск пока не измерены. Ни этот source defect, ни
исправление ещё не доказаны причиной прошлых access violation.

## 2026-10-31 — N3 intermittent reconnect crash

На `4d22079` [COM fixture](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41122495828)
первый Gateway процесс прошёл весь strict сценарий и cleanup, включая массивы,
Unicode, reconnect и subscription. Второй независимый процесс прошёл тот же
путь до Disconnect, но получил `0xc0000005` после отправки следующего Connect;
третий не запускался. Это 1/2 выполненных процесса, не зелёный gate. Добавлены
test-only SDK markers для resolve, открытия и закрытия сессии, а также
наблюдатель AV с адресом/модулем без перехвата исключения; причина и исправление AV
ещё не установлены. Известный из source lifetime риск временных discovery/
resolve worker отдельно требует регрессии и не считается причиной без доказательств.

## 2026-10-31 — N3 fixture array semantics (Windows CI ожидается)

На head `bd6b9f74` Gateway прошёл Discover, Browse, scalar и UI1 array
read/write, но Ints write с HRESULT S_OK не изменил старый массив. Причина
подтверждена исходниками pinned SDK сервера: `SODaSRequest::complete` вызывает
`cache->updateValue`, игнорируя его BOOL; `doUpdateValue` сливает по индексам,
а disjoint bounds [0..1] и [5..7] не пересекаются. Test server теперь явно
моделирует замену массива через SDK `setValue` и возвращает ошибку при неудаче;
strict changed-length и nonzero-bound read assertions сохранены. Это изменение
fixture, не product workaround; новая Win32 проверка ожидается. `Value::Array`
не хранит lower bound; accepted write не доказывает применение значения.
Предыдущий `0xc0000005` на `9553bce` и возможная гонка уничтожения временного
SDK worker остаются открытыми; их причина не установлена этим тестом.

## 2026-10-31 — N3 Gateway crash диагностика

На `9553bce` [COM interop](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41119942026)
прошёл independent SDK client, C ABI и Rust owner, но Gateway live test упал
`0xc0000005` до появления результатов; cleanup сервера/proxy прошёл. В строгий
тест добавлены phase/request/reply markers и `--nocapture`, без изменения
assertions и runtime. Локализация причины и исправление ожидают Windows CI;
этот диагностический шаг не объявляет Gateway или production DA исправным.

## 2026-10-31 — N2 DATE precision, CI candidate

На head `9553bce` Windows VARIANT regression измерил roundtrip DATE с ошибкой
42 нс: ожидаемое целое значение секунды не представляется точно в binary64
DATE. Тест для двух конкретных дат теперь допускает до 1 мкс, сохраняя проверку
типа и не меняя конверсию. Общий Linux stand проверяет этот случай отдельно;
Windows VARIANT повторно проверяет CI. Другие типы по-прежнему сравниваются точно.
На том же head Gateway live упал с `STATUS_ACCESS_VIOLATION`; см. последующую
диагностику, это не доказательство исправности Gateway.

## 2026-10-31 — N2/N3 восстановление CI после 41a5f007 (проверка Win32 ожидается)

Candidate `41a5f007` добавил preview Browse/Discover, Unicode, подписку и
массивы, но это ещё не подтверждённые capabilities. Измерено на этом head:
SDK source-probe Linux и Windows прошли; Win32 core и local COM bridge не
собрались на `PushState small` (коллизия с Windows `small` macro); Linux и
Windows fmt не прошли; Windows Rust также не собрался из-за удалённой
`clear_variant`. Live шаги этих запусков не выполнялись. Runs:
[SDK](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41103146266),
[application](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41103146409),
[local COM](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41103146352).

Имя переменной изменено, существующая WinAPI очистка VARIANT восстановлена,
Rust отформатирован. Локально измерено: `cargo fmt --all -- --check`,
`git diff --check` и 37 тестов Linux stand с реальными Rust-файлами и mock
ABI прошли. Win32 C++/COM и Windows Rust здесь не скомпилированы; точный новый
head проверит CI. Старые результаты live не распространяются на этот код.
Полный `scripts/check-linux.sh` остановился после fmt до компиляции: в offline
Cargo cache отсутствует `serde_json`; это не результат проверки приложения.
N2/N3 остаются открытыми, production DA остаётся legacy; Unicode, browse,
подписка, массивы, поздний callback/teardown и remote требуют live proof.

## 2026-10-30 — N2 SDK Gateway preview (не production)

Опциональный `native-da-preview` включает существующий Gateway/router с SDK
host и scalar Connect/Add/Remove/Read/Write; сейчас Connect только по CLSID.
Добавлены numeric/BOOL/DATE/CY scalar types через SDK variant setters; строки,
массивы и остальные unsupported. Discover/Browse/Test, Subscription и Unicode
ID явно недоступны. Process-level owner повторно использует entry, пока живы сессии,
до явного финального shutdown процесса; зависшая сессия не приводит к
освобождению под вызовом. Финальный SDK terminate ограничен для caller по времени;
последствия timeout и recovery после исключения на C ABI ещё не доказаны. Production по умолчанию остаётся
legacy; N2/N3/N4 открыты.

Локально измерено: Linux stand подключает настоящие файлы Gateway router и
SDK adapter, command/event test с mock ABI прошёл 1/1. Строгий Windows
`sdk_gateway_live` добавлен без skip; compile/link и живое выполнение пока
не измерены. SDK init/reuse и exception guards требуют Win32 interop.
Отдельный C ABI live run 41089436547 завершился exit 32 до Write; добавлена
диагностика исходных connect/add/read HRESULT и фактов для локализации причины.

## 2026-10-30 — N2 SDK C ABI runtime prototype (не production)

Добавлены SDK host/session и I4 sync I/O C ABI и строгий `--live` fixture
сценарий (connect, add, device read, write, remove/re-add и read). SDK владеет
COM/VARIANT; sync I/O отправляется на SDK per-server worker, host destroy должен выполняться на той же thread и только после
завершения сессий. Для Poll group активна с SDK drPolledRefresh, без SDK cyclic
sync-read; остальные типы, Browse, Discover, подписка и production wiring ещё не
реализованы. Прототип имеет Rust-владельческую обёртку с уникальными регистрациями,
разделяемым host для session threads и отдельный live binary, но не имеет
production callers. Локально
измерено 4 stand tests, включая stale/foreign registration с mock ABI; Windows сборка и live run
этого HEAD не измерены. N2/N3/N4 открыты.

## 2026-10-30 — N2 SDK MTA lifecycle defect (проверка Win32 ожидается)

В pinned Softing SOCltEntry успешный `CoInitializeEx(COINIT_MULTITHREADED)`
оставляет `m_coInit == 0`, а `terminate` проверяет это поле как признак
инициализации и не вызывает `CoUninitialize`. Библиотечный patch отдельно считает
успешные вызовы; инициализация и завершение должны выполняться на одной thread.
Win32 probe теперь проверяет COM context после terminate как на оригинальном,
так и на исправленном SDK. Локально измерено: patch применяется к двум точным
blob, 3 Python tests прошли; Win32 компиляция и regression этого HEAD ещё не
измерены. Runtime adapter, live interop и N2/N3/N4 остаются открытыми; production
DA не переключён. Подробности — в devlog.

## 2026-10-30 — N2.1 offline callback fact adapter (частично)

Добавлен ограниченный adapter direct Softing core: callback → C ABI snapshot →
Rust mapping в существующий `DataValue` для VT_I4. Envelope сохраняет mode,
transaction и оба master HRESULT даже для пустого callback; per-item HRESULT,
quality, FILETIME и VT сохраняются отдельно. Failed master/item HRESULT и неизвестный тип
не становятся значением; неверная identity даёт типизированную ошибку. Последний
callback перезаписывается; snapshot требует внешней сериализации и не является
очередью. Результаты не подключены к Engine/production DA; read HRESULT пока
не передаётся в общий Event. Session/registration identity, live I/O, callbacks
при teardown, полное покрытие типов и license closure остаются открыты.

Локально измерено: Linux stand компилирует реальные Rust файлы и проходит 3 теста;
`cargo fmt --all -- --check` проверяется перед коммитом. Windows C++/SDK и
сквозной fixture не скомпилированы локально, строгий Win32 CI должен проверить
точный новый HEAD. Успехи N1 CI к нему не переносятся. N3 live proof обязателен
до N4; capability production не менялась.

## 2026-10-30 — N1 Softing native DA feasibility (не миграция)

**Измеренный Win32 SDK gate:** на head `d375f15f4b57837baeec75d1cf3a7c9b843cb96e` [run 41067236324](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41067236324) прошёл все три native jobs. Реальный direct SODaC/SOClt/SOCmn core слинкован; offline callback до patch: `read_setup=1 read_correct=0 write_setup=1 write_correct=0 unchanged=1`; после patch: `1/1/1/1/1`. Оба процесса exit 0 с ожидаемыми результатами и завершили common/entry lifecycle. Win32 Expat namespace/DTD smoke также прошёл. Это не COM advise, late teardown или live DA.

Для N2 предпочтителен проверенный direct core, не DaSession/TBC facade: последний имеет только header probe, OTB не подключён. Реальные серверные I/O, удалённые серверы, типы, изоляция сессий, teardown и полная лицензия build closure остаются открытыми. Production DA по-прежнему legacy; patch — предложение на уровне SDK, не обход приложения. Результаты относятся к указанному head, CI этого документационного head проверяется отдельно.

Исследован Softing OPC Classic SDK v4.47.1, commit `5130e763998189c822882434c43e6be2eb0174cf`.
Публичные C++ API предоставляют DA browse, sync/async, maxAge,
subscription и raw per-item результаты; Linux compile-only probe заголовков
прошёл. В SDK обнаружен риск неверного сопоставления HRESULT после неизвестного
item handle. Пinned source-method harness показал 6 read + 6 write-cache
несовпадений на 14 read режим/шаблон прогонах; предлагаемый библиотечный patch
устранил их в том же изолированном harness. Это не linked SDK или live proof.
См. [полный N1 audit](testing/native-sdk/softing-4.47.1.md).

CI run 41061743112: Linux source-method probe прошёл; Windows x86 public
headers и baseline source-method прошли, но fixed source-method остановился
на применении CRLF patch. Core configure прошёл, build остановился в CMake
VerifyGlobs из-за обратных слешей пути. Это ошибки нашего setup до SDK
компиляции, не результат SDK. Общий helper теперь нормализует patch и проверяет
исходный blob; CMake нормализует путь до генерации и проверяется отдельно.
Следующий run 41062539737 прошёл оба source-probe и Win32 configure/ZeroCheck;
в core C++ получены `isNull` C2039 и Expat/WinSDK `ELEMENT_TYPE` C2371,
а также ещё не классифицированные ошибки компилятора Expat. Следующий run
41063686408 подтвердил, что предыдущий выбор без common XML неверен: DA Browse
использует `SOCmnVariant::getVARTYPE`, доступный при CMN_XML. Common XML
возвращён; Watch и XML-DA остаются вне test profile. Точные Expat C файлы
собраны раздельно на Linux: namespace/DTD и C-to-C++ linkage прошли;
компиляция SDK core и Expat на Win32 прошла в 41065211900, но core link остановился:
SDK host hook `getInstanceHandle` не был предоставлен. Probe теперь использует
реальный Win32 module handle; в нём нет таблицы сообщений SDK. Run 41066061516 собрал и слинковал Win32 core, а Expat namespace/DTD smoke
прошёл. Core probe завершился до итогов callback, исходный exit code не был
виден. SDK common lifecycle и диагностический runner добавлены для следующего
CI; последующий run 41067236324 проверил init/cleanup и offline callback, как указано выше. Системный Windows/DA
сервер здесь недоступен. UA SDK не менялся; старый production DA worker
сохранён, native DA migration и полная проверка лицензий SDK closure открыты.
Предыдущий published head 2335b8e прошёл Linux/Windows x86 CI run 41051563765;
результат нового head нельзя выводить из предыдущего.

## 2026-10-30 — редактирование профиля активной сессии (частичный R2.3)

Активный профиль остаётся snapshot текущего Connect; сохранение черновика
применяется при следующем ручном переподключении, авто-reconnect продолжает
использовать текущий профиль. Сохранение с reconnect проверяет профиль,
коллизию, RequestId и запись settings до остановки здоровой сессии. Диалог
связан с Connect epoch; поздние события старой эпохи не изменяют новую. При
потерянном ответе Write журнал показывает Unknown, повторной Write нет. Для DA
принятие Connect означает подготовку существующего маршрута, не подключение
worker. Pending хранится в памяти сессии; recent endpoint сохраняется на диск.

Целевые проверки Linux: 5 App тестов и 2 headless UI теста прошли; RU PNG
900/720 просмотрены. Это синтетические события, не физический DA/live proof.
Предыдущий опубликованный head 6d7ab38 имеет успешный Linux/Windows x86 CI
run 41021101530; результаты этого head не относятся к новой работе. Native DA
SDK, revised параметры, UA CacheAllowed, per-item terminal outcomes, полные G/D
и fairness остаются открытыми. Финальный `scripts/check-linux.sh` (Linux x86_64, jobs=1, debug=0,
incremental=0, системный WQY CJK) завершился exit 0: backend 225, CLI
13+2 live, contract 34+3 doctest, Engine 45+2 doctest, GUI lib 241,
UI interactions 240 и 1 Windows-only ignored; внешний Engine stand 45+2.
Первый полный gate остановился на CJK font test из-за ошибочного DejaVu
override, затем тест и весь gate прошли с настоящим CJK шрифтом. CI нового
commit пока не измерен; физический DA и Windows локально не проверялись.

## 2026-10-30 — явный профиль соединения (частичный R2.3)

EndpointSpec хранит явный AcquisitionConfig (mode, requested interval,
read_after_write, freshness); Engine валидирует его до Connect и использует
неизменяемый snapshot для расписания и ordinary Write. GUI предлагает отдельные
черновики UA/DA и показывает requested mode/interval; CLI использует тот же
контракт и `--poll` как alias Poll. UA Poll не создаёт MonitoredItems и не
принимает поток значений, Subscription не включает скрытый периодический Poll.
Старые endpoints без профиля пока остаются в legacy режиме с прежним fallback;
автоматическая миграция глобального интервала и предупреждение ещё не сделаны.

DA реализован только Poll/Cache/Sync, без read-back и без native SDK миграции.
UA CacheAllowed отклонён как текущий пробел реализации OPCLook, а не ограничение
SDK; заявлен только FreshSource. CLI default read_after_write=false для
совместимости, GUI новый UA профиль — true. Revised interval и effective source
пока не показаны; полный per-item terminal API/fairness и DA native SDK открыты.
Некорректный явный интервал или неполный профиль отклоняются при загрузке
настроек через стандартный backup/notice, а не исправляются UI.
Ранние целевые проверки: contract 34+3, Engine 45+2, CLI unit 13;
UA sample Poll live, App snapshot/dedup, Settings backup, GUI interaction и
PNG 900/720 прошли. Профиль ранее не существовал, поэтому все его поля
обязательны; отсутствие всего acquisition остаётся legacy, явный null — ошибка.
CI 41014492173 на прежнем head: Windows success, Linux первый Browse timeout
15s; первопричина не доказана. Тестовый timeout увеличен до 60s с общим 120s
budget, без retries или ослабления проверки Browse.

Финальный Linux gate на текущем code tree: backend 225, contract 34+3
doctest, Engine 45+2, CLI 13+2 UA live, GUI library 236, UI interactions
238 и 1 Windows-only ignored. Внешний Engine stand 45+2, backend stand UA
Poll live прошёл. UI PNG 900/720 просмотрены; short viewport и Cancel проверены
после прокрутки. Exact-head Windows/Linux CI нового коммита ещё не измерен.

## 2026-10-30 — явные Read intents (частичный R2)

Engine резервирует ExplicitRefresh и opt-in WriteReadback вместе с текущими
снимками/periodic Reads, переносит покрытые цели в PendingRequest и сохраняет
новые цели отдельно при занятом слоте. Только коррелированный принятый Wrote
создаёт read-back, push его не закрывает; reconnect отменяет старую эпоху.
CLI `--read-after-write` для UA дожидается коррелированного Read и возвращает
отдельно outcome записи и данные/quality наблюдения. Это временный булев флаг;
общий per-connection профиль и UI выбора пока не готовы. Без флага привычная
политика сохранена. DA Cache-only отказывает в FreshSource до отправки Write.
GUI пока не включает новую опцию; единый end-to-end GUI/CLI workflow не заявлен.
Проверки текущего code tree: полный scripts/check-linux.sh exit 0 (debug=0,
incremental=0, jobs=1): backend 223, contract 33+3 doctest, Engine 42+2,
CLI 13+2 UA sample live, GUI library 233, UI interactions 235 и один
Windows-only ignored; внешний Engine stand 42+2. Wrong-key CLI regression и
ограничение JSON проверены отдельно. Предшествующий прогон остановлен до конца
для исправления ошибочной корреляции; прежний E0463 без установленной причины
зафиксирован в devlog. CI нового head ещё не измерен.
Отдельные terminal outcome API для всех сообъединённых потребителей, полный
G/D и E набор, fairness и native DA SDK остаются незавершёнными.

## 2026-10-30 — результат записи (частичный R2)

UA adapter сохраняет native status записи, включая Good_CompletesAsynchronously,
Uncertain и Bad; DA legacy adapter сохраняет доступный per-item HRESULT. Err в
Wrote означает установленный отказ до native Write; post-dispatch timeout или
service failure дают Unknown с причиной и доступным raw service status. Общая
нормализация используется GUI и CLI; принятая сервером запись не доказывает
физического действия. GUI сохраняет прежний error dialog для Rejected; CLI
возвращает исход и raw status в JSON и ненулевой код для неоднозначного или
отклонённого результата. Текущее значение не заменяется оптимистически.

Проверено: полный `scripts/check-linux.sh` завершился с кодом 0 на Linux
x86_64 (CARGO_INCREMENTAL=0, debug symbols отключены); headless egui/wgpu
сценарии Rejected, NotSubmitted и Unknown выполнены и PNG просмотрены. Это
синтетические UI данные. Первый запуск без Linux target завершился E0463 из-за
неустановленного default i686 target; другой запуск после check дал E0463 для
opclook_locale, причина не установлена. Один повтор прерван из-за заполнения
диска; последующий чистый gate прошёл. Windows x86 и физический DA ожидают CI
и отдельной live проверки соответственно.

Это не реализация WriteReadback/ExplicitRefresh: единая очередь этих целей,
настройка AcquisitionConfig на соединение и миграция DA на полноценный native
client SDK остаются открытыми. Существующий DA COM worker сохранён. Наличие
native DA сервера и Windows/live не проверено локальным Linux прогоном.

## 2026-10-30 — R2.1: начальные снимки через Engine (частично)

Подтверждённые AddItems создают в Engine одноразовую потребность снимка;
GUI больше не отправляет собственный Read после Add. Engine объединяет готовые
ключи с периодическим чтением, резервирует один Read и выдаёт одноразовый
permit; старый permit после нового Connect не допускается. Пустой Read,
повторная регистрация ItemKey в той же эпохе и параллельная отправка отклоняются.
Таблица identity ограничена 100 000 ключей на соединение с явной ошибкой.
Ранний terminal push закрывает ожидание, WaitingForInitialData — нет.
Постоянный legacy fallback Inactive/Failed/poll_only сохраняется. Для UA
начальная задержка использует текущий interval вызывающего frontend, поскольку
revised interval пока не передаётся backend; это не полная реализация R2.

Измерено: Linux Engine — 36 unit и 2 doctest; contract — 31 unit и 3 doctest;
GUI library — 230 тестов, no-hardcoded — 5; CLI — 9 unit и 2 live UA теста; внешний стенд с
реальным Engine файлом — 36 unit и 2 doctest. Формат проверен отдельно.
В одном промежуточном параллельном запуске CLI browse истёк timeout; при
изолированном повторе после сборки CLI тесты прошли. Поздний push и уже
отправленный snapshot могут оба доставить одно значение; live тест сохраняет
оба события и проверяет последующее изменение.

Полный Linux gate на дереве с исправленным test fixture прошёл; UI interaction:
235 passed, 1 Windows-only ignored. Первый полный запуск остановился с E0463
для `opclook_backend`; следующий обнаружил два падения reconnect fixture, те же
два падения были в Linux CI для 74fa313. Fixture исправлен без сброса ledger
или permit; после этого полный gate прошёл. Причина E0463 не установлена.

Остаются открытыми общая очередь WriteReadback/Refresh, raw Write status,
политики AcquisitionConfig и явный Poll/Subscription в GUI/CLI, частичные
Read outcomes, fairness для Browse и все ещё не исполненные строки G/D/C/U/M/E/S/T/A/O.
UA Write сегодня теряет различие Uncertain и Good: автоматический read-back
на такой Ok не включён. Native DA миграция, timestamps и gap не выполнены;
прежний DA backend и UA timeout quarantine сохранены. Windows/DA стенд и
физический сервер не проверены; CI для нового HEAD следует смотреть отдельно.

## 2026-10-30 — R2.1: частичное исправление состояния Read

Если уже отправлено несколько Read одной сессии, ответ или ошибка одного больше
не разрешают периодический Read, пока другой запрос остаётся в Engine. Это
устраняет преждевременное освобождение флага, но не запрещает параллельную
отправку и не реализует очередь snapshot/read-back или остальные требования R2.
UA timeout quarantine сохранён. Полная native DA миграция и AcquisitionConfig
остаются открытыми; старый DA путь не удалён. Подробности аудита SDK — в devlog.

Измерено: регрессия через реальные send/accept/due воспроизвела ошибку до
исправления; после исправления Linux Engine — 28 unit и 2 doctest прошли,
внешний Linux-стенд с реальным исходником — 28 unit и 2 doctest прошли;
`cargo fmt --all -- --check` прошёл.
Windows x86 и физический DA на этом стенде не выполнялись; CI точного HEAD
нужен отдельно. Полные таблицы G/D и C/U/M/E/S/T/A/O не заявляются пройденными.

## 2026-10-30 — R2.ROUTE: Foundation audit и границы готовых библиотек

Добавлен [входной routing document для LLM](llm-update-routing.md), связанный из
AGENTS.md. [Проверка Foundation](opc-foundation-gap-review.md) уточняет revised
параметры, trigger/queue, recovery/gaps, raw Write statuses и DA semantics.
[Карта владельцев](backend-ownership.md) требует сначала R2.0 use/configure/adapt:
не дублировать Publish/recovery/COM lifecycle готовой библиотеки.

Исправлен слишком широкий запрет DA Subscription + Sync Read из прошлого плана:
при реальных capability разовое чтение разрешено, второй постоянный цикл — нет.
Добавлены O01–O35 как ожидаемые проверки; уточнены UA quarantine и snapshot/gap.
Cargo.lock проверен: async-opcua/client 0.19.0. Точный SDK source/recovery audit,
полные DA 2.05a/3.00 и Windows/live остаются открытыми.

Владелец уточнил обязательный результат: [native SDK UA/DA](native-backend-migration.md).
Смена кандидата разрешена, собственный OPC data-plane DA подлежит замене;
реализация миграции в этом коммите ещё не выполнена.

Коммит только документационный. Проверены ссылки/пути/ID/согласованность и diff
whitespace; формулы CSV G/D не менялись. Cargo/rustfmt недоступны, fmt, сборки
и продуктовые тесты не запускались. Результаты исследований не являются
доказательством runtime соответствия.

## 2026-10-30 — R2.TEST: тестовые таблицы и общий конфиг UA/DA

Добавлены [таблицы R2.TEST](testing/acquisition-truth-tables.md) и два полных
CSV по 128 комбинаций: допуск Read и возникновение потребности.
Таблицы задают ожидаемые результаты для нового агента; тесты продукта ещё
не написаны. [Настройки соединения](connection-acquisition.md) определены как
AcquisitionConfig в EndpointSpec: Subscription/Poll, интервал, read-after-write,
freshness; Sync/Async DA отделены от UpdateMode. Исследованы официальные PTC DA
Group/Communications/Quick Client. Текущий DA код читает Cache через SyncIO;
generated Async/callback bindings не означают готовую подписку.

В этом коммите только документация/CSV. Проверены полнота и уникальность CSV,
формулы/сокращённые строки, ссылки и whitespace. Cargo/rustfmt отсутствуют;
fmt, сборки и runtime-тесты не запускались. Настройки в Rust/UI ещё не реализованы.

## 2026-10-30 — R2: утверждён план обновления значений

Утверждён общий механизм Engine для #13/#16/#17 и сохранение происхождения
времени для #14. [План R2](value-refresh-plan.md) фиксирует pending/in-flight,
корреляцию, ошибки, отмену и проверки гонок. Исследование PTC уточнило политику:
один постоянный режим UA (Subscription или Poll), отдельно разовые чтения
снимка/восстановления/после Write/Refresh; скрытая подмена режима исключается
планом. Реализация, миграция настроек и проверка живых серверов ещё не выполнены.
#16 в проверенном main@c4d073b отсутствует; локальная работа из issue недоступна.

Этот коммит меняет только документацию. Проверены whitespace diff, локальные
ссылки и Markdown-ограждения. Cargo/rustfmt недоступны; fmt, сборки и runtime-тесты
не запускались. Исторические результаты ниже не относятся к этому коммиту.

## 2026-10-29 — ширина столбцов таблицы

Ширину столбцов в таблице тегов теперь можно менять перетаскиванием разделителя в заголовке: у `TableBuilder` включён ресайз (раньше он был выключен, и ручки не существовало). Перестановка столбцов перетаскиванием заголовка сохранена; широкая таблица по-прежнему прокручивается горизонтально. Измерено: fmt, GUI library 230, ui_polish_table 20, interaction 236; регрессия `column_separator_drag_resizes_the_column` воспроизводит реальные pointer-события. Запись в issue #15; проверка на физической Windows-мыши не выполнялась.

## 2026-10-29 — значения после рекурсивного добавления

После «Добавить дочерние» значения больше не зависят от того, присылает ли сервер начальное `DataChange`-уведомление: после ответа `AddItems` приложение один раз читает подтверждённые ключи (при активной UA-подписке периодический опрос подавлен). Для колонки «Время изменения» используется `SourceTimestamp`, а при его отсутствии — `ServerTimestamp`. Измерено: fmt, GUI library 229, interaction 236, backend 270; живой CODESYS — 1265 строк рекурсивного добавления, 1241 со значением за ~3 с, время заполнено у всех строк со значением. Записи в issue #13 и #14; физический OPC DA и сервер владельца не проверены.

## Состояние после PR #10

В `main` слиты исправления P2, первые срезы P3–P5 и клавиатурное управление
четырьмя областями. `Tab` / `Shift+Tab` перемещают фокус между шапкой,
таблицей тегов, серверами и подвалом. Стрелки и `Enter` управляют текущей
областью; клавиатурное изменение открывает один текущий тег, а пакетная
запись вызывается отдельной командой с указанием числа целей. Подтверждение,
когда оно включено, начинается с фокуса «Нет». Подробности и ограничения
фокуса, диапазонов выделения и IME — в [журнале](devlog.md).

**Измерено:** Linux и native Windows x86 задания [CI PR #10](https://github.com/boogy777-lgtm/OPCLook/pull/10/checks)
успешны для HEAD `9d05dd2965b6c2081ef33a11cc73aa2edc9188b7`; PR слит merge-коммитом
`0e4d4c310cbc20cba24345657b7e3d340c7861dc`. Проверки будущих коммитов должны
выполняться отдельно. Windows CI собирает и запускает автоматические тесты,
но не заменяет ручную проверку реальной клавиатуры, IME и средств доступности.
Физические OPC DA, UAC, helper и реальные маршруты по-прежнему требуют стенда.

P2–P5 остаются частичными: общий предел/валидация типизированных payload,
часть сочетаний и встроенных виджетов, ввод параметров Browse/Write в палитре
и дальнейшее обследование компонентов не завершены. Палитра пока открывается
из меню. Текущие задачи перечислены в [плане](next-ui-command-plan.md).

## История реализации и локальных проверок

Сведения ниже относятся к отдельным историческим состояниям и не заменяют
результат CI PR #10 выше. Фразы о необходимости CI соответствуют тому
состоянию, на котором они были записаны.

Базовая версия всех крейтов — Rust 1.99; `rust-toolchain.toml` и оба задания CI закрепляют 1.99.1. На базовом коммите до P1 Windows i686 workspace all-targets typecheck прошёл на 1.99.1 с test-only пропуском ресурсов и manifest; Windows runtime не проверялся. Проверки базового PR #8 приведены в [PR #8 checks](https://github.com/boogy777-lgtm/OPCLook/pull/8/checks); они не относятся к текущему HEAD.

Рефакторинг по темам A–H и исправления B1–B20 реализованы. GUI и headless CLI используют общий Engine; контракт, backend и локализация выделены в отдельные крейты. Текущая матрица решений, проверок и внешних ограничений — в [refactoring-status.md](refactoring-status.md); исходные замечания сохранены в [refactoring-plan.md](refactoring-plan.md) и [аудите](audit-2026-10-27.md) как история, а не текущий список задач.

Локальный `scripts/check-linux.sh` завершился успешно для кода `c5762583f96635b37bc8924295703fde9bdccc8b` (до миграции Rust последующие изменения касались только документации): GUI, backend, Engine, contract, locale и CLI, включая живой sample UA и два B15 proxy-теста. После очистки кэша GUI повторно прошли all-target check, обычная сборка GUI/CLI и все GUI test targets. Rust 1.95.0 выполнил Windows i686 workspace all-targets typecheck с `--locked --offline` и test-only пропуском GUI-ресурсов и helper manifest; это не выполнение Windows. Подробные результаты — в [матрице](refactoring-status.md).

Windows CI содержит native unit tests. Результаты [PR #8 checks](https://github.com/boogy777-lgtm/OPCLook/pull/8/checks) относятся к базовому PR; merge текущего стека требует зелёных проверок его точного HEAD. Физические DA, UAC, привилегированный helper и маршруты требуют внешнего стенда.

Пять сцен до F, после F и после H отрендерены и просмотрены; детали и результаты измерения CPU/аллокаций — в [отчёте](reports/refactor-frame-baseline.md). Живой физический OPC DA, Windows UAC, helper pipe и реальные маршруты требуют внешнего стенда. Идентификатор Connect отделяет unsolicited события старого подключения от текущего; детерминированная регрессия и живой UA sample проверяют фильтр и маркировку. Результаты платформенных проверок и ограничения описаны в матрице.

P1: единые палитры, выбор темы в заголовке и проверка контраста реализованы; измерено: `scripts/check-linux.sh` прошёл, GUI — 220 unit, 149 interaction (один Windows-only пропущен), 20 table и 19 theme тестов; детали, измерения и ограничения — в [отчёте](reports/p1-theme-validation.md). P2 выполнен частично, P3 реализован частично в текущей ветке, P4 и P5 начаты частично; актуальный порядок — в [плане](next-ui-command-plan.md). Windows i686 для P1 локально не скомпилирован и не исполнялся: необходим CI точного HEAD; физические проверки Windows остаются открытыми.

P2 в работе: каталог содержит `ui.connect.open`, `session.browse`, `session.write` с явными ID и кодами; GUI и CLI направляют Browse/Write через Engine, а открытие диалога — через локальное действие. Реализованы проверки сессии и протокола, защита подтверждения при смене соединения и фильтр автоповтора Enter. Измерено: внешний Linux-стенд выполнил девять целевых интерактивных тестов; PNG `docs/screenshots/p2-disabled-action-ru.png` просмотрен. P2 полностью не закрыта: требуется определить совместимые границы размеров payload и правила их проверки до построения больших значений; проверка формы UA сейчас выполняется backend после отправки, а не в запросе доступности действия; отмена исключает отправку до dispatch, но не отзывает уже отправленную OPC-запись. Измерено: полный `scripts/check-linux.sh` прошёл; GUI library 220, interaction 158 (один Windows-only пропущен), navigation 16, table 20, theme 19; остальные результаты — в журнале. Windows i686 изменённого кода локально не скомпилирован и не исполнялся, проверит CI; физические DA/UAC/маршруты не проверены.

Уточнение P2: backend UA проверяет форму массива и типы inferred элементов; данные неизвестного типа со смешанными или пустыми элементами массива теперь отклоняются существующей ошибкой, вместо создания некорректного UA массива. Пустой массив остаётся допустимым. Проверка UA выполняется после проверки подписки и возвращает коррелированный `Wrote`. Известные имя пользователя и пароль маскируются в диагностике сессии; обнаружение любых иных секретов в произвольном ответе сервера не обещается. Валидация ввода и выбор совместимого предела размеров остаются открытыми; подробности — в журнале. DA COM на Linux не проверялся.

Измерено после уточнения UA Write: полный `scripts/check-linux.sh` прошёл (backend 219, GUI library 220, interaction 158, один Windows-only пропущен); регрессия также прошла во внешнем Linux-стенде. Windows i686 текущего HEAD не скомпилирован; проверит CI.

Интеграция R1 с P2 подготовлена: запись после Disconnect блокируется при отсутствии эпохи, старое событие не влияет на подтверждение нового подключения. Измерено: целевые Engine, GUI и CLI и live UA прошли; полный `scripts/check-linux.sh` прошёл: backend 220, GUI library 222, GUI interaction 158 (один Windows-only пропущен), CLI 9 unit и 2 live; внешний Linux Engine-стенд выполнил 27 unit и 2 doctest. Предыдущий gate использовал устаревший GUI test binary и не был зелёной проверкой текущего состояния; итоговый повтор выполнен после пересборки. Windows i686 не скомпилирован и не исполнялся, физический DA не проверен.

P2: исправлен общий диалог подтверждения: Enter на кнопке «Нет» отменяет Write, Disconnect и RemoveSession. До исправления headless-тест воспроизводил отправку Write. Проверки границ payload и ранней формы остаются открытыми; приоритет ошибок подписки должен сохраняться. Windows i686 и Windows runtime не проверены локально, необходим CI точного HEAD.

Ручной ввод Write: добавлены предел 1 МиБ UTF-8 на значение и 16 МиБ на расчётную пачку до разбора и копирования запросов. Это новая граница GUI; ввод в виджет уже выделен, прямые типизированные payload не ограничены, проверка формы и общий лимит остаются открыты. Серверные ошибки для отправленных запросов сохраняют прежний порядок.

Оценка 16 МиБ учитывает размер структуры WriteRequest на текущей архитектуре и не является жёстким лимитом потребления памяти. При прямом apply_write ошибка размера предшествует недоступной сессии; в UI кнопка записи при недоступной сессии отключена. CLI имеет собственный предел аргумента 4096 байт.

Измерено для этого дополнения P2: Linux all-target check, сборка GUI/CLI, CLI boundary, shared/CLI тесты с живым UA, GUI library 223 и все GUI integration (interaction 163, один Windows-only пропущен; navigation 16, table 20, theme 19) прошли отдельными запусками. Внешний Linux-стенд подключил реальный файл GUI-тестов через `#[path]` и выполнил 14 целевых тестов; PNG подтверждения с фокусом «Нет» отрендерен и просмотрен. Единый полный запуск прервался из-за ошибки архива зависимости; отдельные GUI тесты прошли с временным `codegen-units=1` для async-opcua-core-namespace. Windows i686 текущих изменений не скомпилирован и не исполнялся; проверит CI точного HEAD.

P3 подготовлен частично: Mod+N для открытия подключения берётся из каталога, контекстные клавиши из локального реестра; сравнение кандидатов и ограничения — в [отчёте](reports/p3-keymap-comparison.md). Защищены проверенные пути Enter и IME, но не доказана защита всех встроенных контролов. Измерено: `scripts/check-linux.sh` прошёл на Linux; backend 220, GUI library 225, GUI interaction 188 (один Windows-only пропущен), navigation 16, table 20, theme 19. Внешний стенд с реальным `ui_interactions.rs` через `#[path]` выполнил 25 P3 тестов. Windows i686 не скомпилирован и не исполнялся, необходим CI точного HEAD; реальные Windows IME, физические раскладки и физический OPC DA не проверены. P2 остаётся частичным; P4 и P5 развиваются отдельно.

P3, уточнение: подписи F5, Enter/F2, Delete и переключения панелей формируются из локального реестра; конфликтный тест проверяет все каталоговые привязки против локальных. Из подсказки пункта «Добавить выбранный» удалено ложное утверждение об эквивалентности Enter в дереве; проверка до исправления воспроизвела неверную подсказку. Краткие обозначения стрелок и Shift+Page ещё статичны, `session.write` не привязан напрямую к Enter/F2. Доступность и полноценное поведение всех платформенных IME остаются открытыми; Windows CI для точного HEAD обязателен.

P4 в работе: создан первый срез палитры из меню. Поиск использует локализованное название, семантический ID и код; `ui.connect.open` вызывает существующее UI-действие после закрытия палитры и повторной проверки. Доменные `session.browse` и `session.write` пока показаны недоступными с причиной отсутствия контекста: их типизированные payload не создаются автоматически. Открытие по клавише и реальный ввод параметров доменных действий остаются открытыми.

P4: при появлении другого диалога/импорта палитра закрывается, а клавиатурные события текущего кадра не передаются фоновым обработчикам. При незавершённой IME-композиции и отсутствии `Commit`/пустого `Preedit` приложение продолжает блокировать клавиши до завершения композиции или потери фокуса окна: это fail-closed ограничение, доступно управление указателем; поведение реального Windows IME не проверено.

Измерено для первого среза P4: Linux GUI interaction — 204 теста прошли, 1 Windows-only пропущен; no-hardcoded — 5 тестов прошли; внешний Linux-стенд с реальным тестовым файлом через `#[path]` — 14 целевых тестов прошли. PNG `docs/screenshots/p4-palette-ru.png` создан и просмотрен. `cargo fmt --all -- --check` и `git diff --check` прошли. Единый полный `scripts/check-linux.sh`, Windows i686 typecheck и Windows runtime для P4 не выполнены; точный HEAD требует CI. Физические OPC DA и реальный Windows IME не проверены.

P5 начат: вынесена локальная кнопка с необязательной причиной недоступности. Она использует текущие стили egui и возвращает Response; App/backend и вычисление доступности остаются у вызывающего кода. Применена к адаптеру локального действия и кнопке записи; прежняя причина сохраняется только там, где уже существовала (для не writable и открытого подтверждения новые причины не добавлены). Полное обследование компонентов остаётся открытым.

Измерено для первого среза P5: полный Linux `scripts/check-linux.sh` прошёл, включая live UA; backend 220, GUI library 228, interaction 204 (один Windows-only пропущен), navigation 16, table 20, theme 19. Внешний Linux-стенд подключил действительный файл компонента через `#[path]` и выполнил две регрессии: обычный/двойной клик и disabled с доступной причиной. PNG активной и недоступной кнопки просмотрены. Windows i686 текущего кода не скомпилирован и не исполнялся, требуется CI точного HEAD; P5 остаётся частичным.

Клавиатурная навигация: четыре глобальные области Header → Tags → Servers → Footer (Tab/F6, Shift для обратного направления), включая пустые области. В Tags стрелки перемещают фокус и прокручивают нужный тег; Enter/F2 редактируют только фокусированный ItemKey, поле открывается с выделенным значением. Подтверждение открывается с фокусом No, Left/Right выбирают ответ, Enter исполняет сфокусированный ответ. По No/Escape запись не отправляется. Servers имеет отдельный курсор списка и подфокус дерева; Header использует действующие меню, Footer — действующие вкладки, кнопки и Script. Верхний диалог владеет клавиатурой и фоновая область отключена; системное сообщение приоритетнее и временно приостанавливает CSV. IME, авто-повторы, перестановка/удаление строки и смешанные события проверены синтетически; настоящий Windows IME и физические раскладки не проверены. Детали и область охвата — в журнале. Windows i686 локально не скомпилирован и не исполнялся, требуется CI точного HEAD; физический OPC DA не проверен.

Совместимость темы P1 сохранена: при открытом Options доступен только фоновый селектор темы, синхронизирующий черновик; остальные фоновые действия отключены. Клавиши открытого popup темы не передаются Options, синтетическая IME-композиция блокирует активацию и Escape в popup.

Множественное выделение: Ctrl+стрелки двигают только курсор, Ctrl+Space переключает выбранность, Shift выделяет диапазон по anchor ItemKey, удержанный Ctrl+Shift дополняет исходный набор и сокращает диапазон при обратном движении. Контекст/двойной клик меняют один тег, для пачки предусмотрена явно названная команда меню и отображение количества целей. Измерено: полный Linux gate зелёный (GUI interaction 235, один Windows-only пропущен; Header/Footer 7); внешний Linux-стенд выполнил 36 целевых тестов. Фокус, выделенный текст и No по умолчанию просмотрены на PNG. Native Windows UI/IME и физическое OPC оборудование не проверялись.


## 2026-10-31 — N1 inventory после CRLF repair

На c7ff4dc native jobs остановились до компиляции: verifier честно обнаружил
изменённый package-preview.py, чей profile hash не был обновлён вместе с
исправлением LF/CRLF. Повторно просмотрен точный diff: только нормализация
patch bytes и передача через stdin для reverse verification, без изменения
SDK inputs, dependencies или notices. Обновлён только этот SHA-256.
Все profile hashes локально совпадают; 4 inventory и 7 package tests проходят.
COM cache-release fix и полная упаковка пока не проверены новым Win32 runtime.


## 2026-10-31 — N1 absolute build-trace roots; 96fd624: 8/9 jobs

Exact head 96fd6249eeac06bd0e3bd039cd15e189f460f328 passed App Linux/Windows
(41158256649), SDK4 (41158256627) and COM2 (41158256863). Both native matrix
variants now pass strict fixture cleanup, Device/Fresh, Engine readback,
blocked-write isolation/shutdown/host-reuse and write-exception gates. These are
local fixture results, not remote/other-server or production-switch acceptance.

The remaining preview-package job 41158256861 compiled the no-hook bridge and
x86 release CLI and passed reverse SDK patch verification. It then rejected
required include paths: CLI arguments were relative while MSVC /showIncludes
reported absolute paths. The packager now resolves both verified roots before
the existing strict trace check; missing generated inputs and old SDK headers
still fail. Real temporary-path regression fails before and passes after this
change; package tests8/8 and inventory tests4/4 pass, with the reviewed profile
hash updated. The packaged executable has not yet passed its real CLI read.


A09 подготовлен отдельно: один test-only SDK syncRead(2) должен подтвердить
реальный общий S_FALSE и per-item availability; отдельный Gateway batch делает
независимые reads на4 keys Good/denied/uncertain/bad. Это не один групповой вызов
Gateway. Actual SDK HRESULT/quality/AddItems и cleanup ещё проверит Win32 CI;
локальный source/mock runtime52/52 и mixed-read C++ stub прошли.

## 2026-11-01 — пара34: IME и мигрированный профиль UA

Code head `45e730269cf4de67018274c58f49faa97ff2cc0a`; CI точного
head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41332998789), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41332998718), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41332998908), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41332998737). Windows i686 library 269/269, оба новых теста выполнены и прошли. P3: реальный headless UI тест до фикса обнаружил
переключение OnlyVars при IME preedit + Space; существующий checkbox и сравнение
итогового значения устранили это. После исправления тест 1/1, весь
`ui_interactions` 258 passed / 1 Windows-only ignored; PNG актуального UI
отрендерен и просмотрен. Обычный Space и pointer при preedit сохранены.
Это синтетические события, не physical Windows IME.

M09/M03–M04: старые настройки с 5 с через Settings::load сохраняют явный
Subscription/FreshSource профиль и предупреждение о миграции. Live sample
server, ограниченный одним monitored item, вместе с Engine/Gateway проверил
initial terminal Read, push первого item и предупреждение; управляемое время
показало отсутствие periodic due для явного профиля, а legacy None выдал и
завершил реальный fallback Read. Финальный повтор 1/1 за 13.99 с. Отсутствие
due не является независимым wire-счётчиком. PollOnly — внутренний признак
отсутствия мониторинга, warning для явного профиля сообщает об отключённом
опросе; дефект не подтверждён. Возможна гонка выделения порта в тестовой
фикстуре bind(0)/drop. Внешний UA и Windows не проверены.

Взаимное ревью выполнено; `cargo fmt --all -- --check` и `git diff --check`
прошли на интегрированном дереве. SDK pins, frozen9ba, default legacy DA,
production Async Unsupported и открытый N4 сохранены. Остановленный SDK
mutation/drain diagnostic не повторялся.

## 2026-11-02 — пара35: палитра и ожидание Browse

Code head `18318996be83962aefbf6fcdbba15c017cbcc9d8`; CI точного head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41364953966), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41364953997), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41364953969), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41364953960). Оба новых теста выполнялись и прошли на Windows i686. Исторические записи о неготовых P4 открытии и параметрах устарели:
`shortcuts.rs` уже открывает палитру Mod+P, typed Browse/Write используют
существующие действия и покрыты `p4_keyboard_palette_typed_browse_and_unknown_result`,
`p4_palette_write_reuses_typed_dialog_and_confirmation` и IME-тестом.

P4/P3: pointer double click по доступной команде во время IME preedit был
ошибочно заблокирован как клавиатурное действие. На реальном UI harness с
корректным интервалом двойного клика 16 мс старый код fail, исправленный 1/1
pass; disabled Write остаётся недоступным. Удалён только keyboard IME guard
с pointer-события, существующие availability и keyboard guards сохранены.
Первый ошибочный вариант фикстуры с неверным временем не является доказательством.
Полный Linux headless UI 259 passed / 1 Windows-only ignored, отдельный
real-file stand 1/1, render p4_palette_ru 1/1 и PNG просмотрен с Linux DejaVu
fallback. Physical Windows IME и CJK-рендер не проверялись.

S11/E: тест реального Engine с test_skip_dispatch, управляемым временем и
синтетическими ответами удерживает Browse A; Refresh и WriteReadback для
одного key объединяются, B получает конечный MissingResult без ожидания A,
после Browse A один Fresh Read возвращает terminal с обоими видами demand.
Poll/CacheAllowed делает различие Fresh видимым в выбранной команде. Это unit,
не live OPC и не измерение сетевого maxAge. Целевой тест 1/1, Engine lib 98/98,
внешний stand с реальным lib.rs 1/1. Нового scheduler или production defect
по Engine не заявлено. Взаимное ревью и fmt интегрированного дерева прошли.

Возможность прямого `Engine::send(Read)` при занятом Browse — отдельная
непроверенная гипотеза; сначала сверить контракт и Gateway, не объявлять баг.
Production DA legacy, Async Unsupported, N4 и SDK pins без изменения.
Остановленный SDK mutation/drain diagnostic не возобновлялся.

## 2026-11-02 — пара36: CSV IME и ошибка Browse

Code head `1c714b5ff5a21efcf839a57e3b4814d5d4369870`; CI точного head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41368397307), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41368397284), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41368397369), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41368397376). Оба новых теста выполнялись и прошли на Windows i686. P3: до фикса synthetic IME preedit + Space на Cancel отменял
работающий импорт, на Close закрывал завершённый. Существующий ImeSafeClick
защищает обе кнопки; обычный Space и pointer во время IME сохранены. На
реальном UI harness отдельные before/fail подтверждены для Cancel и Close,
после fix 1/1 включает Running/Completed/Cancelled и три типа ввода. Linux
ui_interactions 260 passed / 1 Windows-only ignored, external real-file stand
1/1, PNG просмотрен с DejaVu fallback. Тест использует 500k синтетических
строк для удержания Running, не benchmark. Physical Windows IME/CJK не проверены.

S11: в настоящем Engine с test_skip_dispatch/controlled replies обычная
коррелированная ошибка Browse освобождает pending Refresh, поздний Browse
reply отвергается, один Fresh Read даёт Received terminal. Engine lib 99/99,
external #[path] stand 1/1; это не timeout/quarantine/live transport или
wire maxAge proof. Тест покрывает путь отказа без production-изменений.

Прямой Engine::send(Read) при ожидающем Browse не признан дефектом: G matrix
намеренно допускает оба pending, UA actor исполняет handle последовательно,
а CLI direct DA использует последовательный сценарий; pending не доказывает
одновременного wire I/O. Более широкий контракт остаётся предметом проверки.
Взаимное ревью и fmt интеграции прошли; legacy DA, production Async Unsupported,
N4 и SDK pins не менялись. Остановленный SDK mutation/drain не повторялся.

## 2026-11-02 — пара37: UA Read timeout и SDK inventory

Code head `7512ede914548b3a1c57cb892ccf2ee4014bfc2d`; CI точного head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41437651018), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41437651016), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41437651049), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41437651012). Новый live test выполнен на Linux и Windows i686. UA O29/S03 частично: test-only loopback proxy задерживает
ReadRequest конкретного Level NodeId, после предварительного Read для кеша
OperationLimits. На действительном UA worker и sample server получены
TimeoutRead, Disconnected(SessionClosedAfterTimeout), NoConnection для
queued Read, затем новый Connect/Add/Read прошёл. Реальный целевой тест 1/1
за 37.55 с; внешний stand с актуальным backend lib.rs 1/1 за 38.18 с.
Это не полная проверка Engine S03, не независимый wire-counter отсутствия
повторного Read и не доказательство bounded join тестового proxy. Первое
построение прервалось до теста из-за ошибки архива зависимости; повтор с
codegen-units=1 прошёл. Production SDK pins/код не менялись.

N1: verify-license-closure.py теперь отклоняет скрывающие tracked изменения
index-флаги assume-unchanged и skip-worktree в проверяемых SDK путях. До
исправления реальный временный Git fixture ошибочно принимал изменённый source
в обоих случаях, после исправления оба subtests проходят; verifier suite 5/5,
package tests 8/8, Cargo notices 14/14, чистый pinned SDK inventory 271 entries.
Это source inventory guard, не legal clearance, не выпуск и не N4 switch.

Взаимное ревью выполнено, fmt интегрированного дерева прошёл. Production DA
остаётся legacy, Async Unsupported, N4 и внешние gates открыты. SDK
subscription-mutation/drain diagnostic, остановленный automatic check с причиной
possible cybersecurity risk, не повторялся; его gate не закрыт.

## 2026-11-02 — пара38: S03 UA timeout и Cargo license evidence

Code head `2c52d547e29194119c81e125878ff5e76eb9845e`; CI точного head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41451560037), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41451559860), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41451560027), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41451559885). Live S03 Linux 1/1 38.13с, Windows i686 1/1 50.07с; Windows private preview package прошёл. S03: между correlated UA Read TimeoutRead и Disconnected Engine
мог назначить старой сессии R2 для pending WriteReadback. Существующий
UaRecoveryPhase::Stopped теперь закрывает этот интервал; PendingRequest хранит
исходные read keys для корреляции timeout даже после Remove. Без нового
scheduler/owner. Неподходящие key, request/epoch, DA, ordinary error и late
reply покрыты отрицательными тестами; новый Connect восстанавливает работу.

На одной live fixture actual Engine/Gateway + sample UA server + Read-hold
proxy baseline `8777c9f` FAIL за 38.03с на назначении R2, после исправления
PASS 1/1 за 43.71с. Проверены R1 terminal TimeoutRead, W1 readback terminal
Cancelled(Disconnected), Initial Received после reconnect и Gateway Joined.
Remove→timeout отдельно воспроизведён и исправлен. Engine lib 103/103,
real-file stand 10/10. Loopback None-security, bind(0)/drop race, отсутствует
независимый wire counter и отдельный deadline proxy join; внешние серверы и
полная S03 matrix не доказаны. Остановленные SDK diagnostics не запускались.

N1: collector проверяет соответствие license metadata установленному registry
Cargo.toml, а сам manifest — checksum-verified архиву Cargo.lock. Два tamper
сценария до исправления ошибочно принимались, после отклоняются; notices
17/17, SDK inventory 5/5, package 8/8. На Linux проверены реальные metadata
и архивы Windows i686 target: 183 packages / 94 notices / 0 missing. Затем CI проверил private Windows
package; legal clearance остаётся открытым. Profile hash обновлён только
для изменённого collect-cargo-notices.py; SDK pins не менялись.

Взаимное ревью и fmt интегрированного дерева прошли. Production DA legacy,
Async Unsupported, N4 и внешние/release gates открыты.

## 2026-11-02 — пара39: наблюдение cleanup S03 и итоговая проверка SDK

Code head `476fcec0338a8fd67b20e2c1b3fa74e449dd66b9`; CI точного head прошёл 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41461674483), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41461674478), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41461674619), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41461674582). Исправленный collision test и S03 fixture 2/2 прошли Linux и Windows i686. S03: тестовая HeldBrowseProxy фикстура теперь посылает stop и
ожидает is_finished с бюджетом, проверяя join; timeout и panic не считаются
успехом. Старый Drop заблокировался с удержанным потоком в отдельном child,
остановленном внешним timeout 2с. Новые тесты проверяют timeout→повтор false
→release→join, sticky panic, Drop при unwind и zero budget. Actual checkout
2/2 37.67с (наблюдённый proxy join 5.110325мс), real-file stand 2/2 41.02с
(join 5.103038мс). Это bounded polling и наблюдаемый join фикстуры, не жёсткий
OS deadline или полное production cleanup; Drop после неудачи может ожидать
ещё один бюджет. Независимый wire counter/remote и прочие S03 случаи открыты.

N1: final patched SDK `package-preview.py::verify_sdk` использует тот же
`verify_visible_index`, что clean source verifier, до git diff, сохраняя
normal clean filters. На исходном packager Git fixture с обоими flags и
clean/modified selected input дал 4 failing subtests; после исправления
package 8/8, verifier 5/5, notices 17/17. Настоящий pinned SDK с двумя
штатными patches прошёл verify_sdk; helper включён в package evidence. Обновлён
только hash изменённого package-preview.py, SDK pins неизменны. Это source
integrity gate, не legal clearance и не N4.

Взаимное ревью и fmt интеграции прошли. Legacy DA по умолчанию, production
Async Unsupported, N4 и внешние/release gates открыты. Остановленный SDK
subscription-mutation/drain diagnostic не повторялся.

Первый code `aee7847b` не принят: Linux backend 270 passed / 1 failed /
1 ignored, test_server_moves_off_a_taken_port не смог захватить фиксированный
порт 48710 (AddrInUse). На baseline с внешним holder проблема воспроизведена.
Исправление `476fcec0` назначает и удерживает порт через bind(127.0.0.1, 0)
в collision fixture и общем SilentServer (ранее 48612/48613/48617); прежние
номера были заняты при after-проверке: collision 1/1 c OPC Connect, U1 8/8,
real-file stand collision/silent 2/2. Внутренний TestServer fallback всё ещё
использует free_port bind/drop и имеет отдельную потенциальную гонку.
CI нового точного head прошёл 9/9; прошлый failure не переименован в pass.

## 2026-11-02 — пара40: UA test listener и DA shutdown isolation

Code head `5ade14eec04618d4a34b5ed814f7269da5a9bf23`; CI exact head 9/9: [SDK4](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41468743723), [COM2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41468743647), [App2](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41468743779), [package1](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41468743680). Windows i686 ran both new tests and fallback test.
UA test-only TestServer теперь удерживает OS-bound listener и передаёт его
в существующий SDK `Server::run_with`, fallback bind port 0; URL/port из
listener. Controlled source-extracted baseline проиграл конкуренту порт,
после fix listener удержан; actual fallback и OPC Connect 1/1, reservation
1/1, real-file stand 2/2, backend lib 272 passed/1 ignored. Это не устранение
всех других free_port calls и не proof readiness heuristic.

DA N3 test-only MockHost: blocked Connect A и healthy B при shutdown — B
teardown, detached=1, после release A teardown. Actual Router test 1/1
2.02с и real-file stand 1/1 2.01с; это не real COM, независимый join или
OS deadline proof. Production defect не заявлен. Взаимное ревью и fmt
прошли; SDK pins, default legacy DA, production Async Unsupported и N4
не менялись. Остановленные SDK diagnostics не запускались.

## 2026-11-02 — пара41: About IME и DA Router shutdown

Code `47119cd216a164821957c8adfe178a3b72abe5b9`; CI exact head 9/9. About Close
при IME preedit + Space закрывал окно; actual UI baseline fail, после
ImeSafeClick pass с ordinary Space и pointer. UI 261 passed / 1 ignored,
real-file stand 1/1, PNG просмотрен; это synthetic IME, не physical Windows.

N3 Router test-only: synthetic retired panic и blocked Connect вместе дают
panicked=true/detached=1; после release наблюдается teardown. Actual checkout
1/1 и real-file stand 1/1; MockHost, не actual COM и не отдельный join/OS
deadline. Production defect не заявлен. Взаимное ревью и fmt прошли.

S03 wire no-repeat остаётся открытым: существующий proxy удерживает
единственный TCP reader, поэтому счётчик в нём не доказывает отсутствие R2.
Необходим independent observer с positive control и корректным framing.
SDK pins/default legacy DA/Async Unsupported/N4 неизменны. Остановленный
SDK mutation/drain diagnostic не повторялся.
