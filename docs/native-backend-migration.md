> С 22.12.2026 сведения об интерфейсе, реализации DA и сборке ниже относятся к предыдущей версии. Текущие решения и проверки описаны в [Rune и rust_opc](rune-rust-opc.md) и [статусе](status.md).

# R2.NATIVE — обязательная миграция на нативные OPC-клиентские библиотеки

**N6 PARTIAL / exact-head CI pending (2026-11-05):**
[построчный индекс](testing/acquisition-evidence-matrix.md) и
[CI checklist](testing/n6-exact-head-ci.md). Текущая база `b4bc724` с
незакоммиченными N3/N4/N5/N6 изменениями не имеет точного commit SHA.

**N1.LICENSE — CLOSED BY OWNER DECISION (2026-11-05):** это не юридический
анализ; grant и release notices остаются неразрешёнными.

**N4 CLOSED, production switch (2026-11-05):** Windows DA всегда использует
native Softing adapter; legacy OPC COM data-plane удалён. Vendored no-hook x86
bridge позволяет собирать проект без `SOFTING_RUNTIME_LIB_DIR`. Локальные
fixture gates и discovery regression пройдены. Remote OPCEnum/DCOM/auth,
независимый vendor/physical DA и production Async остаются внешними
residuals; [N4 readiness](testing/native-sdk/n4-switch-readiness.md).

Дата: 2026-10-30. Основание: прямое указание владельца проекта.
Статус: требование и план миграции; замена runtime этим коммитом не выполнена.
Вход: [routing table](llm-update-routing.md).
Этот документ уточняет прежний план: самостоятельное дописывание OPC data-plane
в приложении не является допустимым способом закрытия пробелов библиотеки.

## 1. Обязательный результат

OPC UA и OPC DA полностью используют готовые нативные клиентские библиотеки для
операций протокола и его жизненного цикла. Смена кандидата разрешена владельцем;
повторное подтверждение выбора кандидата в рамках этой задачи не требуется.
Проверить фактический API и совместимость до переноса production path.

Нативная библиотека здесь — Rust/native клиентский SDK, который реализует
соответствующие OPC операции. windows-rs и generated COM declarations —
ABI-инструменты, а не завершённая OPC DA клиентская библиотека.
Вынести старые прямые COM-вызовы в новый файл и назвать его SDK — не миграция.

## 2. Что обязана покрывать библиотека

| Слой | Ответственность |
| --- | --- |
| UA native SDK | SecureChannel/Session, service calls, Publish/acks, monitored items, protocol recovery и request lifecycle |
| DA native SDK | OPC server/group/items, native sync/async операции, callbacks/transaction, COM ownership/lifetime |
| Тонкий адаптер OPCLook | Конфиг -> готовый API; native typed result -> общий contract; capability и identity mapping |
| Engine OPCLook | Продуктовая политика режима, объединение целей чтения, fairness/backpressure, GUI/CLI command correlation |
| UI/CLI | Настройка соединения и представление фактов/ошибок; протокол не реализуют |

Если SDK сам предоставляет нужный scheduler/coalescing, сначала использовать
его. Engine не должен строить вторую таблицу того же wire lifecycle.
Отдельная продуктовая RequestId допустима только как логическая корреляция,
с однозначным mapping к native request/transaction.

## 3. Запрещённые способы закрытия пробелов

- Собственные IOPC client calls, COM callbacks, VARIANT memory owners и DA
  async transaction engine в production OPCLook вместо клиентской библиотеки.
- Второй UA Publish/reconnect/Republish/Transfer loop поверх живого SDK loop.
- Vendor-name исключения, скрытое переключение Subscription/Poll и выдуманные
  effective параметры.
- Emulation подписки циклическим Read под названием Subscription.
- Сведение неизвестного/Uncertain/Good subtype к безусловному success.
- Дублирование готовой library capability только потому, что API ещё не изучен.

Безопасная валидация внешних данных, типизированная диагностика Unsupported и
сохранение unknown/gap — обязательные части адаптера, а не протокольная эмуляция.

## 4. Допустимый выбор при пробеле

| Проверенный факт | Решение |
| --- | --- |
| Нужное поведение уже есть в публичном API | Использовать API |
| Есть штатный параметр SDK | Настроить и показать effective result |
| SDK выдаёт нужные данные другим типом | Тонкое преобразование без повторной реализации протокола |
| Обнаружен воспроизводимый дефект SDK | Исправление на уровне самой библиотеки либо другой кандидат; не обход в App/Engine |
| Capability отсутствует | Сменить библиотеку; до готовности честно Unsupported/disabled |
| Библиотека не даёт проверить обязательный invariant | Кандидат не принят; продолжить сравнение |
| Library fork нужен для устранения дефекта | Изменение локализовать в библиотеке с регрессией; явно показать владельцу scope, не прятать копию SDK в приложении |

Дефект библиотеки сначала воспроизводится минимальным тестом. Локальный fork не
является разрешением писать vendor-specific обходы и должен иметь ясный
upstream/replacement путь. Новая зависимость не считается доказательством качества.

## 4.1. N1 Softing public-source probe

Предпочтительный N2 кандидат — direct SODaC/SOClt/SOCmn core Softing
v4.47.1, закреплённый commit `5130e763998189c822882434c43e6be2eb0174cf`.
[Run 41067236324](https://github.com/boogy777-lgtm/OPCLook/actions/runs/41067236324)
на head `d375f15f4b57837baeec75d1cf3a7c9b843cb96e` собрал и слинковал
Win32 core, проверил SDK common/entry lifecycle и offline callback до/после
library patch. Оригинал воспроизводит оба дефекта status alignment; patch
исправляет их при сохранении input. Детали в [N1 audit](testing/native-sdk/softing-4.47.1.md).
Это не live I/O или COM advise/late teardown. Следующий тонкий адаптер должен
использовать direct core; DaSession/TBC проверен только по заголовкам, OTB не
подключён. Реальный сервер, remote, типы, session isolation, teardown и полный
license closure ещё требуют проверки. Production DA не заменён; SDK patch
остаётся отдельным предложением, не App/Engine workaround.

## 5. Кандидаты и текущая позиция

| Протокол/кандидат | Позиция | Недостающие доказательства |
| --- | --- | --- |
| UA async-opcua 0.19.0 | Текущий native SDK, сохранить первым кандидатом | Exact locked source/trace recovery, revised state и raw write outcomes |
| DA opc_da 0.3.1 | Первый кандидат для feasibility по опубликованным callback/AsyncIo API | Реальный stream, версии методов, типы/status/time, cleanup, x86 Windows |
| DA opc_da_bindings / rust_opc safe client facade | Альтернативный native facade для сравнения | Покрытие нужных функций/версии, полноценность безопасного API, Windows/lifetime |
| DA opc-da-client / bytehound-opc-da-client | Дополнительные кандидаты | Async Rust facade не доказывает native Async/Subscription; нужны те же проверки |

Первоисточники кандидатов: [opc_da API](https://docs.rs/opc_da/latest/opc_da/client/index.html),
[rust_opc repository](https://github.com/ronbb/rust_opc),
[opc-da-client API](https://docs.rs/opc-da-client/latest/opc_da_client/),
[bytehound API](https://docs.rs/bytehound-opc-da-client/latest/opc_da_client/).
Фактический выбор фиксируется по контрактным проверкам, а не по названию crates.

## 6. Проверка перед выбором DA

1. Проверить API и закрепить версию; подтвердить реальный COM I/O, а не только await.
2. Проверить Browse/Read/Write/Subscription, Cache/Device, Sync/Async,
   initial result, per-item failures, quality/timestamps и raw HRESULT/status.
3. Проверить x86 Windows, локальную и удалённую сессию, callback после shutdown,
   re-add/late response, bounded cleanup и изоляцию двух сессий.
4. Прогнать контрактные таблицы C/U/E/S/T/A/O через native backend.
5. Выбрать библиотеку, которая покрывает обязательные способности без ручного
   клиентского COM слоя в OPCLook. Отсутствующие необязательные функции отключить явно.

## 7. Порядок миграции

| Шаг | Результат |
| --- | --- |
| N0 | Инвентаризация: операция -> native API/version -> нынешний собственный путь |
| N1 | Feasibility двух DA кандидатов; выбрать один по доказательствам и закрепить |
| N2 | Adapter за существующим contract; GUI/CLI и Engine не зависят от конкретного SDK |
| N3 | Контрактные проверки и Windows interop выбранного пути |
| N4 | Переключить production DA на native SDK; удалить старый OPC COM data-plane |
| N5 | UA: использовать имеющийся SDK API/config, удалить доказанные дубликаты |
| N6 | Настройки соединения, truth tables, status/devlog/audit и CI точного HEAD |

### Статус 2026-11-05

**N3.LIFETIME — CLOSED, local fixture scope.** Реальные Win32 SDK/COM тесты
reconnect 1/1, remove/re-add 1/1, session isolation 1/1, pending shutdown 1/1,
strict cleanup PASS; покрыт held callback через Disconnect и same-ID новый
Connect/registration. Remote/vendor/other-server остаются внешними гейтами.

**N5 — CLOSED, audit scope.** Locked `async-opcua` 0.19 свёрнут с
O01–O28/OF01–OF12; второго Publish/ACK/Republish/Transfer/alias owner нет;
мёртвый wrapper `report_negotiated` удалён; requested/revised lifetime/keepalive
наблюдаемы в CLI/UI. Остаточные protocol gaps перечислены в
[карте](testing/ua-n5-partial-audit.md) и отнесены к R2.6/recovery.

**N4 — CLOSED, production switch.** Windows DA selector всегда использует
`softing_da.rs`; legacy `da.rs`, `com.rs`, `da_variant.rs` и `opc/` удалены.
Vendored no-hook x86 bridge из pinned SDK с двумя patches и official OPCF
inputs лежит в `native/softing-da/lib/i686-pc-windows-msvc`; `build.rs`
использует его без `SOFTING_RUNTIME_LIB_DIR`. Локальные gates: gateway 1/1,
reconnect 1/1, remove/re-add 1/1, isolation 1/1, pending shutdown 1/1,
strict cleanup PASS. Remote/vendor DA и production Async остаются внешними
residuals, не блокирующими production switch; [N4 readiness](testing/native-sdk/n4-switch-readiness.md).

Не вводить два постоянных backend одновременно для одних и тех же тегов.
Изолированное сравнение на тестовом сервере разрешено.
Удаление старых файлов идёт только после анализа их использования; системные
WinAPI операции сети/UAC/nethelper не удаляются под видом OPC data-plane миграции.

## 8. Критерий завершения

Production paths UA и DA используют native SDK. В OPCLook не остаётся своей
реализации OPC transport/session/callback lifecycle. Все библиотечные пробелы
закрыты API/config, библиотечным исправлением или сменой кандидата.
Общие политики и контракт не разветвлены по именам библиотек.
Проверки O30–O35 и остальные затронутые строки пройдены на реальных entry points;
физические Windows/DA ограничения перечислены честно.

### N2.1 частичный offline срез

Добавлена граница SDK callback → ограниченный C ABI snapshot → Rust contract
mapping VT_I4. Empty callback сохраняет envelope; сырой per-item HRESULT ещё
не связан с terminal Event. Последний callback не является очередью. Реальное
FFI wiring, session identity и live interop не доказаны; N2/N3/N4 открыты.
### N4 update 2026-11-05

Windows DA uses the native SDK with the vendored x86 bridge and no legacy
fallback. The production switch and local gates are closed; remote/vendor DA and
production Async remain external residuals. N1.LICENSE is closed by owner
decision, not legal analysis.
