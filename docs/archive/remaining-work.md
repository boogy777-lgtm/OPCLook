> С 22.12.2026 сведения об интерфейсе, реализации DA и сборке ниже относятся к предыдущей версии. Текущие решения и проверки описаны в [Rune и rust_opc](rune-rust-opc.md) и [статусе](status.md).

# OPCLook — оставшаяся работа и выполнение парами

**Full permitted UA:** CODESYS22 passed/1 failed (нет LDS fixture4841), один
hostname-localhost case excluded by restriction; S03 sample2/2 separately.
CMD restored0/Good, state0/Good read-only; no inferred transition semantics.
[Exact evidence](testing/ua-full-live-2026-11-05.md). Post-cleanup C: ENOSPC
обойдён отдельным owned D: target: build/root/backend292/0/1 PASS; hook19exe
реально слинкованы (--no-run), standalone native-live/lease build PASS, stand5/5;
guard regression5/5, fmt/diff-check PASS. #12 CLOSED completed с external
LDS/mDNS residual, не full unfiltered green/COM/remote acceptance.
LDS/mDNS, remote DA/no stand, production Async и exact-head CI остаются открыты.
C: near-full остаётся инфраструктурным ограничением; successful builds on owned
D: target/temp, не очистка чужих caches и не исправление диска C:.

**Current console runtime:** CMD/state Good baselines 0/0; минимальный
0→1→0/restore тест 1/1, exact write-push с CMD `OPCUA_TEST_WRITE_NODE` 1/1;
Good push1 и восстановление CMD0 подтверждены независимыми CLI Read после
каждого теста. State наблюдался0/Good, semantics не выводились.
[#12 proof/#21 local resolution](testing/codesys-cmd-write-proof.md).
LDS, remote DA без стенда, production Async и exact-head CI остаются открыты.

**Newest CMD blocker:** discovery 1/1, но Session не установлена; fresh
CurrentTime push 0/1 с `Stopped(0x80550000 BadSecurityPolicyRejected)`, четыре
baseline Read CMD/state timeout. Baselines unknown, 0 Writes/restore не нужен.
Сначала подтвердить рабочую UA Session без обхода security; [#21 evidence](testing/codesys-policy-blocker.md).
Remote DA OPEN без стенда; предыдущий TCP-refusal диагноз стал историческим.

**Latest CMD follow-up:** CMD-разрешение получено; кандидатная пара
`GVL_Emulator_Additions.Cmd_ChokePanelActive` / `ChokePanelActiveSwitch`.
Но текущий `127.0.0.1:4840` возвращает ConnectionRefused 10061 на оба baseline
Read. 0 Writes/targeted runs; повторить только после восстановления доступности
стенда и получения Good baseline/проверяемого restore. Remote DA OPEN без стенда.

**Write follow-up:** read-only найден `MAIN_PRG.reserve_int` = 1/Good, но его
роль в active PLC не подтверждена (IDE bridge unavailable; source says cmd/state
bench placeholder). Не писать по одному имени reserve: требуется disposable
независимая переменная/подтверждение пользователя. 0 новых Writes/targeted runs.
Remote DA остаётся OPEN внешним blocker без стенда; никаких acceptance claims.

**2026-11-05, #12 continuation:** discovery owner и Variables oracle исправлены
и проверены на CODESYS; безопасный write-push harness требует явно разрешённого
disposable `OPCUA_TEST_WRITE_NODE`, которого нет, поэтому PLC Writes не выполнялись.
LDS `127.0.0.1:4841` отсутствует; эти два prerequisite-прогона остаются красными,
не засчитаны как PASS. Read-only live 19 distinct passed, включая новые CODESYS
requested/revised facts 1/1; [подробности и issue update](testing/issue-12-update.md).
`ua_write` не запускать с его default arbitrary writable probing; перед live
записью нужен approved test-tag и panic-safe restore. Existing #12 обновлён одним
комментарием, остаётся OPEN. Offline root/CLI и backend 292/0/1 PASS; CI pending.

**N6 PARTIAL:** [индекс stable IDs](testing/acquisition-evidence-matrix.md),
[exact-head CI checklist](testing/n6-exact-head-ci.md); полная приёмка и CI
ожидаются.

**N1.LICENSE — CLOSED BY OWNER DECISION:** не юридический анализ; grant и
release notices остаются неразрешёнными.

**N4 — CLOSED, production switch:** Windows DA всегда native, legacy OPC COM
data-plane удалён; vendored no-hook bridge позволяет сборку без env; локальные
gateway/reconnect/remove-readd/isolation/pending-shutdown gates 1/1 со strict
cleanup. Remote DCOM/OPCEnum/auth, vendor/physical DA и production Async
остаются внешними residuals. [Readiness/inventory](testing/native-sdk/n4-switch-readiness.md).

Дата: 2026-11-01. Поручение владельца: продолжать все оставшиеся задачи плана
парами исполнителей GPT-6.1 Terra High. Это рабочая очередь существующих
планов, не новый функциональный scope и не утверждение о завершении миграции.

## Последний подтверждённый срез

Пара33: native overlap gate принят в обоих COM inputs наd401c27d, all9 CI passed.
SDK mutation diagnostic остановлен автоматической проверкой (possible
cybersecurity risk); только source audit,0 mutation tests, gate открыт.


Пара32 принята: exact84396da7 прошёл9/9, включая metadata cap guard и оба
forced Async DA2/DA3 COM inputs. Root backend270/0/1knownignored74.38с.
Следующая пара33 ниже ещё не выполнена.


Preceding pair31 code5fcaab98 passed9/9, including data Read cardinality,
repaired deadline and both COM admission gates. Latest843 acceptance is above.


`22a1348` прошёл все9 jobs (SDK4/COM2/App2/package1). Forced DA2 иDA3
Sync probes прошли в обоих i686 COM inputs со strict cleanup, как и прежние
native gates. Per-read counter deltas доказывают request kind; числовой max-age
на сервере и physical/remote interop остаются отдельными проверками. SDK ACK
candidate принят только как unit/source research3+2+16. Production Async
остаётся Unsupported. Подробные receipts и scope — в status и двух ledgers.

SDK readiness/racefix/drain принят как воспроизводимый исследовательский
артефакт: [точные измерения и границы](testing/ua-sdk-readiness-drain-proof.md).
Fresh Engine/Gateway15.45с, SDK-observed Closed/Complete30.93с, recovery16/16,
ACK Drop/incarnation2/2. Одна ReactivatedSession/subscription, closed gate →
metadata-ready ACK → SDK replay/drain → snapshot53.5 → push54.5; history unknown.
Production SDK pin/App не меняются; общий порядок Push/Read, NewSession,
несколько subscriptions и secure recovery этим кандидатом не приняты.

Пара30 на656 получила8/1: native facts прошли оба COM и O18/O19 прошли Windows
backend, но выявлен старый deadline contract gap. Controlled repair и root
backend268/0/1knownignored прошли; 266c683d прошёл9/9; не считать6569/9.
[Deadline proof](testing/ua-deadline-proof.md).

Пара30 исправляет production adapter Read batching для O18/O19; root backend
268/0/1knownignored прошёл. Native Async failure/quality live gate прошёл оба COM inputs на656;
полный исправленный head ждёт отдельной приёмки. [Read proof](testing/ua-read-limits-proof.md)
фиксирует scope: SDK type-loader и unscoped identity/новые timeout races отдельно.
SDK readiness/drain Engine research остаётся на frozen9ba source; не считать
его автоматически совместимым с новым Read-loop и не менять receipts без port.

## Правило исполнения

1. Выбирать две независимые доступные задачи с учётом зависимостей и фактического
   кода. Каждому исполнителю — отдельный worktree, branch и CARGO_TARGET_DIR.
2. До кода фиксировать Class/Inv/N+1/Defect и владельцев файлов. Общие contract,
   workflow, status, audit и routing интегрирует родитель после review.
3. Использовать API выбранных SDK. Не создавать второй OPC transport, scheduler,
   recovery или COM owner для библиотечной способности.
4. Интегрировать пару одним пакетом проверки. Различать code head, результаты
   CI, mock/stand и live. Не отменять нужные проверки новыми несвязанными правками.
5. После проверки переходить к следующей паре. Внешний блокер одной задачи
   фиксировать и продолжать независимые задачи; не выдавать mock за стенд.
6. Не запускать новые функции вместо исправления подтверждённого regression
   текущего пакета. Production переключать только после его собственных гейтов.

## База

- A–H и B1–B20 базового рефакторинга: выполнены согласно refactoring-status.md.
- P1, темы: выполнена. Не повторять эти изменения из старых чекбоксов.
- Native preview code `46339cc`: 6 CI jobs и 3 отдельных Gateway процесса прошли.
  Это локальная приёмка, не закрытие всех N2/N3/N4 и R2.

## Пары и измерения

| Пара | Задачи | Результат |
| --- | --- | --- |
| 01 | N2.TEST, N3.ISOLATION | `36fa668`: все 6 CI jobs success, Gateway 3/3 и live two-session gate 1/1; см. status |
| 02 | N3.PENDING-IO-SHUTDOWN, N1.LICENSE inventory/guard | `70357117`: SDK3/3 и COM success, shutdown5.003833с/Busy/release/cleanup; app2/2, все6 jobs success |
| 03 | R2 UA CacheAllowed/maxAge, N1 official MIT OPC Core build inputs | `690a830`: все8 jobs success, wire1234/0 и обе Win32/COM matrix прошли |
| 04 | R2 negotiated subscription facts, N2L09 SDK host reuse | `690a830`: sample1000→2000 и host reuse в обоих native matrix прошли; UI/recovery ещё open |
| 05 | R2 legacy profile migration M03/M04, N2L10 Write-task exception | df2bf1d: SDK4+COM2+Linux success; Windows PKI isolation-test failure, bounded driver fix pending |
| 06 | R2 per-key Read terminal API, P4 typed palette/epoch guards | cb3: SDK4/COM2 success; App252 library tests/platform прошли, menu-label assertions fixed47e6558; actual counterfactual/4PNG pendingCI |
| 07 | E02+GUI/CLI read-outcome consumers, preferred MIT/no-hook preview package | Code reviewed;6 Engine+2 buffer tests и7 packaging+4 license tests локально; actual app/package pendingCI |
| 08 | R2.T distinct time facts/ordering, N2 Device/Fresh read | Code reviewed;5 time policy+1 propagation и43 native mock tests; integration/Win32/GPU pending |
| 09 | Engine native Fresh/readback integration, CI/nohook packaged CLI proof | Code reviewed; actual Engine/CLI/Linux tests прошли, новый Win32/package proof pending |
| 10 | P2 payload limits, P3/P5 embedded/numeric controls and inventory | Реальные Engine/App/CLI и GUI tests прошли; PNG/native Windows input отдельно |
| 11 | SDK UA recovery/identity, SDK DA Async source/prototype | UA3 live scenarios pass privately; strict-first notification failed; Async test-only/no production cap, i686 pending |
| 12 | G/D/fairness/Drop, UA Engine/App/CLI consumers | be960ff: App2/SDK4 success,8PNG viewed; COM cleanup иpackage reverse repair pending; UA branch ещё private |
| 13 | SDK async prototype review, UA Browse/metadata identity | Typed raw HRESULT review и SDK pre/post scope tests локально; actual Asynci686 pending |
| 14 | Late Add quarantine, UI context generation | SDK3 cut/timeout tests pass; Engine91/App267 private context tests; следующий integration/CI pending |
| 15 | UA per-key metadata/negotiated UI, SDK notification facts | Linux Engine93/App268/backend264+1knownignored; real SDK access/restart/gap/overflow and panel render passed; new WinCI pending |
| 16 | SDK first-notification and Republish evidence, DA failure facts | Server defect and client gap isolated; DA mock47/48 and typed facts; i686 strict test pending |
| 17 | N1 verified notice texts, SDK-only replay prototypes | Inventory183/94/295854bytes/missing0; library before/after stand; production pins unchanged |
| 18 | Initial Connect/recovery scope, SDK checked Async lifetime | Initial scope accepted in b94303f; checked lease remains test-only, own Win gates pending |
| 19 | Native session/manager lease, SDK fault probes | Linux runtime50/50; Deadline/cut/watch evidence recorded; new i686 lease execution pending |
| 20 | Primitive arrays coverage/BOOL validation, Engine SDK replay boundary | Existing codecs reused; before/after BOOL regression; Engine1/1 + fresh runner1/1; Win arrays pending |
| 21 | Actual native CI wiring, SDK failure-visibility gate | Both COM inputs wired; actual SDK window guard PASS + guard-only counterfactual FAIL, fresh runner reproduced |
| 22 | Native async two-session isolation, secured UA reconnect | Mock51/51; real secure1/1 + fresh runner1/1 NewSession; found/fixed SDK base-destruction retirement order, new Win CI pending |
| 23 | A08 late SDK callback, TransferSubscriptions acceptance | Held actual-callback gate prepared, Win pending; public secure Transfer Good raw observer1/1+fresh1/1, destination mapped state still absent |
| 24 | O23 active subscription + Sync one-shot, secure token renewal | Engine/SDK request-counter gate prepared, Win pending; original SDK verified secure token1→2, same Session/sub/item,1/1+fresh1/1 |
| 25 | A09 actual item/quality failures, SDK bounded readiness handoff | A09 passed both81f/6c COM; readiness fixes reviewed as research, no production pin/Async switch |
| 26 | Forced SDK DA1 source route, generic single-slot Async values | DA1 passed both81f COM; generic fixture passed both6c COM with cleanup; no physical DA1/productionAsync claim |
| 27 | Native generic CI acceptance, SDK shared recovery guard and scoped drain | 6c all9green; SDK16+ACK2 and fresh Engine15.45с/Closed30.93с research accepted; one-subscription ReactivatedSession only |
| 28 | SDK namespace-cache identity audit, test-only native Async Gateway correlation | Namespace source-only risk, no measured fix; Gateway mock54/49-nohooks, Linux typecheck and both f787 COM live gates passed; no production Async claim |
| 29 | Negotiated DA2/DA3 Sync routes, SDK Publish per-ACK results | DA source/mock54, pinned fragments and both22a COM live gates passed; SDK fixed3+ACK2+recovery16 and full40-file/path guards passed as research |
| 30 | UA Read OperationLimits, native Async failure/quality facts | Original Read5/limit3 fails, O18/O19 live and root backend268+1knownignored pass; native facts both COM accepted; repaired266 all9 accepted |
| 31 | UA data Read excess response, native Async admission | Source before/fail after/pass, normal live O18/O19 2/2; native54/source pass, admission both5fca COM accepted; exact5fca all9 accepted |
| 32 | UA metadata-cap cardinality, forced Async DA2/DA3 | Source before/fail after2/2; Windows317/0/1+1filtered, both843 COM routes/cleanup accepted, all9 passed |
| 33 | Native callback across reconnect; SDK drain scope audit | Native d401 bothCOM1/1 cleanupPASS, exactall9. SDK dynamic mutation stopped; source audit only, original gate open |
| 34 | OnlyVars IME; migrated UA profile at monitored capacity | `45e73026` 9/9; UI before/fail→after/pass, live sample 1/1, explicit no due vs legacy real fallback; physical IME and external servers open |
| 35 | P4 pointer/IME; S11 held Browse coalescing | `18318996` local UI before/fail→after/pass and Engine98/98; exact-head CI 9/9; synthetic UI and controlled Gateway scope |
| 36 | CSV controls/IME; S11 Browse error | `1c714b5f` local UI before/fail→after/pass, Engine99/99; CI exact head 9/9; synthetic UI/controlled Gateway |
| 37 | UA Read timeout worker; N1 SDK index guard | `7512ede9` local live worker 1/1 + stand 1/1; verifier before/fail→after/pass, 271 entries; exact-head CI 9/9 |
| 38 | S03 Engine timeout gate; N1 Cargo metadata integrity | `2c52d547` live baseline/fail→after/pass, Engine103/103; registry manifests/metadata tamper checks; exact-head CI 9/9 |
| 39 | S03 test proxy cleanup; N1 final SDK index guard | `476fcec0` local fixture 2/2, verifier regressions after/pass; exact-head CI 9/9 |
| 40 | UA test listener handoff; DA mixed shutdown | `5ade14ee` backend272/1ignored, Router mock 1/1, exact-head CI 9/9 |
| 41 | About IME; DA Router panic + blocked shutdown | `47119cd2` local UI261/1ignored, Router mock1/1; CI exact head 9/9; wire observer open |

Пара 01 исправила начальное состояние fixture после честного отрицательного
NOCONFIG verdict на `a004b226`. Проверка на `36fa668` подтвердила
RUNNING → FAILED → RUNNING во всех трёх процессах и read/write/read-back B
до освобождения device-write A. Это не remote/другой DA server proof.

Пара29 приняла forced DA2/DA3 actual gates на22a в обоих COM inputs.
Не повторять эту локальную приёмку как отсутствующую и не называть её remote.
SDK per-ACK results проверены in-process в disposable library overlay; остаются
wire/server variations и production observability/adoption, namespace scope,
multiple subscriptions, transfer/secure cases. Production Async/N4 не включены.

## Пара32: выполненные gates

Exact84396da7 прошёл9/9. Metadata cap требует ровно один валидный result,
иначе bounded fallback; malformed wire и cap-query races отдельно.
[UA proof](testing/ua-read-limits-proof.md). Forced DA2/DA3 Async routes прошли
оба COM inputs, callback/deltas/cleanup подтверждены; это client force на
локальном multi-version server, source max_age0, не physical/freshness proof.
[Native proof](testing/native-sdk/async-version-routes.md).

## Пара33: исходные candidates и текущий ограниченный scope

Пара32 принята. Native gate принят наd4019/9; SDK dynamic candidate
остановлен автоматической проверкой и не возобновляется. Исходные требования
ниже не являются найденными production defects.

| Ветка | Следующий bounded gate | Точный scope и границы |
| --- | --- | --- |
| Native N3.LIFETIME/A08 | Held subscription callback через Disconnect/new Connect epoch того же SessionId | Existing `sdk_late_callback_live`/`opcl_da_test_late_*` barrier держит старое88. Router detaches old worker на Disconnect; требуются новый Connected/registration пока callback held, затем release, отсутствие88 в новом epoch и новый99/fresh Read, strict cleanup. Existing A08 remove/re-add same epoch и Async reconnect after retirement это не доказывают. Если SDK locks блокируют interleaving — recorded blocked/fail, не post-retirement pass. Event deadlines и release-on-drop обязательны; это subscription, не Async Read callback или remote proof. |
| UA R07/O11–O12 research | Source audit only; dynamic gate blocked | Автоматическая проверка остановила diagnostic: possible cybersecurity risk. Mutation tests0, verified defects/fixes0. [Source audit](testing/ua-sdk-drain-scope-audit.md); frozen9ba/pins не менялись. Не повторять dynamic mutation diagnostic. |

Native pending Async lease `mem::forget` не превращать в cleanup proof; не
создавать новый owner/worker ради теста. Не возобновлять namespace/Cancel2 crash
diagnostics или остановленный SDK subscription-mutation/drain diagnostic. Remote/secure/physical/vendor и production/legal/N4 gates отдельно.

## Пара34: исходные source-reviewed candidates

Native33 принят; исходные гипотезы пары34 приведены ниже для истории. Результат пары34 — в последней записи status; CI code head прошёл 9/9. Остановленный SDK drain-mutation diagnostic не повторяется.

| Ветка | Доступный gate | Исходные evidence и границы |
| --- | --- | --- |
| P5/P3 UI | OnlyVars checkbox при IME composition | `src/ui/navigation.rs` использует raw checkbox, общий `components::checkbox` уже защищает keyboard IME. `App::set_ua_browse_vars_only` может сбрасывать/перечитывать подключённое дерево. Existing UI test покрывает pointer, не IME. Требуется actual UI before/fail, existing helper и final-value difference (raw Response::changed может остаться true), normal keyboard + intentional pointer во время IME, headless/render QA. Без нового backend/state owner; physical Windows IME отдельно. |
| M09/M03–M04 | Migrated UA profile + limited monitored capacity через actual Engine/Gateway | Existing migration test проверяет persistence/warning; capacity test использует legacy None; Engine no-fallback test вручную seeds failed session. Нет сквозного среза old settings seconds5 → explicit migrated profile → limited sample server → warning/finite initial Read/no hidden periodic fallback, при сохранении monitored push и comparison legacy None. Source `PollOnly` projection при explicit no-fallback потенциально неоднозначен; сначала измерить contract/UI wording, defect не заявлен. Никаких SDK drain/recovery mutation, pin или новых protocol owners. |

OnlyVars defect подтверждён и исправлен; M09 live gate пройден локально, дефект PollOnly не подтверждён. См. status; CI точного head прошёл 9/9. Пара35 проверила данные кандидаты по исходникам: Mod+P и typed Browse/Write уже реализованы; узкие pointer/IME и held Browse coalescing результаты — в status. Следующая пара выбирается по коду и точным receipts.

## Очередь по зависимостям

Точный состав следующих пар уточняется по результатам предыдущей. Пункты одной
строки не означают обещание общего коммита или одновременную правку одного файла.

| ID / план | Оставшаяся способность или проверка | Условие закрытия |
| --- | --- | --- |
| N3.LIFETIME | Late callback, remove/re-add/epoch, failure/timeout teardown и независимость сессий | **CLOSED (local fixture)**: реальные entry points и negative cases пройдены (reconnect 1/1, remove/re-add 1/1, isolation 1/1, pending shutdown 1/1, strict cleanup PASS); локальный proof не назван remote. Remote/vendor/other-server и произвольные crash interleavings — внешние гейты N3-interop/N4 |
| N1.LICENSE | Полный состав зависимостей собираемого native SDK и notices | Проверенный source/build closure, версии/лицензии/распространяемые notices; новых прав использования не предполагать |
| R2.3 / N5 | UA CacheAllowed/maxAge и negotiated requested/revised параметры | **CLOSED (audit scope)**: [O/OF карта](testing/ua-n5-partial-audit.md) и consumer-фикс; SDK maxAge/CacheAllowed используется, requested/revised lifetime/keepalive наблюдаемы в CLI/UI, sample-server maxAge/negotiated 2/2. Остаточные O02–O09/O11–O12/O17/O22 и CODESYS-specific/wire gaps остаются видимыми и отнесены к R2.6/recovery |
| R2.3 / M03–M04 | Миграция старых профилей и прежнего fallback | Существующее поведение не меняется молча, профиль и уведомление сохраняются и тестируются |
| R2.1–R2.2 / R2.4 | Per-key terminal outcomes, coalescing и fairness с Browse | Каждая действительная потребность имеет исход; занятый слот не теряет новые цели, другая работа не голодает |
| R2.5 | Source/server/received времена и происхождение результата | Метки раздельны от mapping до UI; старый Read/Push не выдаётся за новое состояние, операция завершается отдельно от отображения |
| R00 / R04–R12 / N5 | Оставшиеся Foundation cases: SDK recovery, queues/filter, limits, aliases и initial result | **CLOSED (crosswalk)**: сверены locked SDK и O/OF-таблицы; второго Publish/recovery/alias owner нет; библиотечные способности не реализованы повторно; gaps явно перечислены в [карте](testing/ua-n5-partial-audit.md) |
| P2 | Общие пределы размера/глубины payload и ранняя форма действия | Один типизированный механизм для GUI/CLI, сохранён порядок ошибок и подтверждений |
| P3 | Оставшиеся контекстные клавиши, фокус, встроенные виджеты и IME | Headless регрессии и честно отделённые ручные платформенные проверки |
| P4 | Ввод параметров Browse/Write в палитре и клавиатурное открытие | Тот же каталог/Engine/подтверждение, что у остальных способов вызова |
| P5 | Обследование и выделение повторяющихся компонентов UI | Небольшие show(model, style) компоненты с тестами; без собственного backend/state owner |
| N4 | Production native DA и удаление прежнего OPC COM data-plane | **CLOSED, production switch**: Windows DA всегда native; legacy COM удалён; vendored no-hook bridge, сборка без env; gateway/reconnect/remove-readd/isolation/pending shutdown 1/1 со strict cleanup. N1 закрыт владельцем (не legal analysis); remote/vendor DA и production Async остаются внешними residuals. [План](testing/native-sdk/n4-switch-readiness.md) |
| R2.6 / N6 | Полная матрица G/D/E/S/T/C/U/M/A/O, упаковка и согласование планов | Доказательства по стабильным ID, точный code head, итоговые настройки/документы и CI; число строк CSV не число пройденных тестов |

Пара28 приняла test-only DA Async Gateway RequestId/epoch/registration
fixture на обоих f787 Win32 inputs. Production facade/cancel/version/cleanup
policy и late callback через новый Connect остаются отдельными гейтами. Namespace-cache
[source audit](testing/ua-sdk-namespace-cache-audit.md) выявил риск по SDK source,
но не дал измеренного defect/fix: этот gate остаётся открытым. Непроверенный
SDK prototype не включать в production или в accepted patch packet.
Остальные DA method/capability и UA recovery gates выбирать по source audit. P2 и автоматизируемые P3/P4 gates
уже выполнены; physical Windows и N4 нельзя закрыть локальными mock/fixtures. Подтверждённые regressions исправлять перед новым
функциональным пакетом. Дальнейшие пары выбирать по фактическим зависимостям.

## Внешние гейты

Remote/другой DA server, реальные UAC/маршруты и ручные Windows IME/раскладки
не доказываются текущим локальным SDK fixture или синтетическими событиями.
Если нужного стенда нет, сохранять эти гейты открытыми и выполнять остальные
задачи. Не ослаблять критерии production переключения без решения владельца.

## Источники

- [Текущий статус](status.md) и [routing](llm-update-routing.md).
- [R2](value-refresh-plan.md), [native миграция](native-backend-migration.md).
- [P1–P5](next-ui-command-plan.md), [матрица рефакторинга](refactoring-status.md).
- [Таблицы приёмки](testing/acquisition-truth-tables.md).
### N4 update 2026-11-05

N1.LICENSE is CLOSED BY OWNER DECISION, not legal analysis; unresolved grant
and release notices remain documented. N4 production switch is CLOSED: Windows
DA is native-only, legacy COM is removed, and the vendored no-hook bridge builds
without `SOFTING_RUNTIME_LIB_DIR`. Local gateway/reconnect/remove-readd/
isolation/pending-shutdown gates passed 1/1 with strict cleanup. Remote/vendor
DA and production Async remain external residuals.
