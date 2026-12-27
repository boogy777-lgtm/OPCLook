# U31.1 · Интерфейсы OPC DA в Ronbb и OPCLook

На 27 декабря 2026 года GitHub вернул для `Ronbb/rust_opc:master` ревизию [da44a99265f9706618bbe506c98f714f2aa46f0b](https://github.com/Ronbb/rust_opc/commit/da44a99265f9706618bbe506c98f714f2aa46f0b). В [Cargo.lock](../Cargo.lock) закреплена эта же ревизия. В [opc_da_bindings 0.4.0](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/lib.rs) модуль `bindings` закрыт. Методы в [сгенерированном ABI](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/bindings.rs) требуют отдельной безопасной обёртки в клиенте SDK.

Проверены [DaClient](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/client/mod.rs), [DaGroup](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/client/group.rs), [ItemPropertiesClient](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/client/properties.rs) и [преобразование VARIANT](https://github.com/Ronbb/rust_opc/blob/da44a99265f9706618bbe506c98f714f2aa46f0b/opc_da_bindings/src/abi.rs).

| Операция | Доступно в OPCLook | Что требуется в безопасном API Ronbb | Контрольный опыт после подключения |
|---|---|---|---|
| `IOPCSyncIO2` | `DaGroup::read` выбирает Cache или Device через `IOPCSyncIO` | `ReadMaxAge` с индивидуальным возрастом, результатом и временем каждого элемента | Сравнить нулевой, конечный и максимальный возраст на меняющемся теге |
| `IOPCGroupStateMgt2` | `state` и `revised_update_rate` дают параметры группы. Пустой `OnDataChange` принимается без изменения значений | `SetKeepAlive` и `GetKeepAlive` с согласованным периодом | Запросить два периода, проверить ответ и отсутствие ложной смены значения |
| `IOPCItemSamplingMgt` | Период группы, пауза отдельных элементов через `set_items_active` | `Set/Get/ClearItemSamplingRate` и `Set/GetItemBufferEnable` с результатом по каждому дескриптору | Два тега с разными периодами, отказ одного, переполнение и отключение буфера |
| `IOPCBrowse` | Дерево использует `IOPCBrowseServerAddressSpace`. Свойства выбранного тега читает `IOPCItemProperties` | `Browse` с продолжением и освобождением страницы, `GetProperties` для набора ItemID | Пройти две страницы, отменить обход, проверить повторяющийся маркер и отказ одного свойства |
| `IOPCAsyncIO2/3` | Работает подписка `OnDataChange`. Явные чтение и запись синхронные | Запуск операции с ID транзакции и отмены, `Cancel2`, завершения чтения, записи и отмены, `RefreshMaxAge` | Отмена до и после завершения, частичный ответ, поздний ответ старого сеанса |
| `IOPCItemIO`, `WriteVQT` | Работа с зарегистрированными элементами группы, запись только значения | Безопасное чтение по ItemID вне группы и запись значения с качеством и временем | Проверить чтение без изменения группы. Для записи использовать только выделенный испытательный тег |
| Массивы и `BYREF` | Скалярные значения. `value_to_abi` отклоняет `Bytes` и `Array`, `value_from_abi` отклоняет неизвестные VT и модификаторы. Ошибка декодирования может завершить чтение всего пакета | Проверка границ SAFEARRAY, ограничение размеров, владение и копирование ссылочных данных в SDK для чтения, свойств и уведомлений | Пустой, двумерный и чрезмерный массив, строка по ссылке, скаляр рядом с неподдерживаемым типом |

## Что можно проверить сейчас

- [Сеанс DA](../crates/backend/src/bff/da/session.rs) использует `status`, `add_group`, `add_items`, `remove_items`, `validate_items` и `set_items_active`. [Свойства](../crates/backend/src/bff/da/session/properties.rs) используют `available`, `values`, `lookup_item_ids` и `error_string`. Ограничение количества свойств действует после возврата списка из SDK.
- Для [обхода](../crates/backend/src/bff/da.rs) и [уведомлений](../crates/backend/src/bff/da_subscription.rs) сохранены интерфейсы `opc_da_abi 0.3.1`. При паузе клиент отбрасывает уведомления. После возобновления он сравнивает время DA в рамках одного подключения. При совпадающих или отсутствующих метках отличить задержанное уведомление по времени нельзя. Для смены клиентского дескриптора без перерегистрации требуется клиентский метод `SetClientHandles`.
- [Сервер в процессе](../crates/backend/src/bff/da/session/tests.rs) проверяет путь через Ronbb, включая отказ при отсутствии интерфейса свойств. Сценарий `keepalive_accepts_null_arrays_and_missing_data_is_reported` проверяет обработчик пустого уведомления. Период KeepAlive на сервере он не задаёт.

## Межпроцессный тест в Windows x64

[Результат на `79a3031`](https://github.com/boogy777-lgtm/OPCLook/actions/runs/52124333488/job/161176254392). [Сценарий CI](../scripts/ci-da-mocks.ps1) собирает [OPC Foundation Core Components `efe0d1d1`](https://github.com/OPCF-Members/OPC-Classic-CoreComponents/tree/efe0d1d1ea86a8a727bf26a501a261765e836766) и регистрирует COM-прокси на одноразовой машине GitHub Actions. Сервер работает в отдельном процессе на том же компьютере. После каждого профиля CI снимает регистрацию сервера. В дистрибутив OPCLook эти файлы не входят.

Оба профиля используют `OPC.OpcTestServer_x64.1`. Сначала запускается исходный OpcTestServer DA 2.05a. Во второй сборке те же классы открывают через таблицы COM шесть интерфейсов DA 3 из базовых классов OPC Foundation. Обе сборки возвращают `OPC DA 2.05a Test Server` и версию продукта `3.1.3` в GetStatus. Профиль различается по ответам COM. [Проверка через Ronbb](../crates/backend/tests/da_mock_interfaces.rs) сверяет каждый ответ QueryInterface.

| Объект | Интерфейсы | DA 2.05a | Профиль DA 3 |
|---|---|---|---|
| Сервер | IOPCBrowseServerAddressSpace, IOPCItemProperties | S_OK | S_OK |
| Группа | IOPCItemMgt, IOPCSyncIO, IOPCAsyncIO2, IOPCGroupStateMgt | S_OK | S_OK |
| Сервер | IOPCBrowse, IOPCItemIO | E_NOINTERFACE | S_OK |
| Группа | IOPCSyncIO2, IOPCAsyncIO3, IOPCGroupStateMgt2, IOPCItemSamplingMgt | E_NOINTERFACE | S_OK |

[Тест рабочего потока OPCLook](../crates/backend/tests/da_live.rs) выполняет одинаковые операции на двух профилях. В журнале зафиксированы следующие результаты.

- Группа активна. Запрошено 1000 мс, согласовано 1000 мс. Для `Test/Int32` получены VT_I4, права чтения и записи, значение 42, качество Good и метка времени через подписку и оба режима чтения. Свойство 6 (Server Scan Rate) равно 100 мс. Поиск связанного ItemID для этого свойства вернул `0xC0040203`. Значение свойства и ошибка поиска сохранены раздельно.
- ValidateItems и AddItems отклонили `Test/Missing` с `OPC_E_UNKNOWNITEMID` (`0xC0040007`). Соседние Int32 и String сохранили свои значения и успешно удалены.
- После паузы кэш сообщил `0x001C`, прямое чтение вернуло `0x00C0`. После нового подключения тест повторно зарегистрировал тег и явно запросил паузу. При возобновлении кэш вернулся к `0x00C0`.

Значения не записывались. Проверка QueryInterface подтверждает доступность интерфейса. Специальные методы DA 3 из таблицы выше клиент не вызывал. Удалённая активация DCOM, автоматическое восстановление GUI после сетевого обрыва и промышленные серверы требуют отдельного стенда.

## Промышленный стенд DA 2 и DA 3

Обнаружение категории DA 3 через OPCEnum подтверждает только регистрацию категории. Для каждого сервера провести [проверку чтения и подписки](rune-rust-opc.md#чтение-с-отдельного-сервера-da) локально и через DCOM. Записать ProgID, версию, разрядность, ревизию клиента, параметры запроса, согласованные значения, HRESULT вызова и отдельных тегов. Если операция недоступна в SDK, отметить «вызов не отправлялся».

Для отдельной проверки без записи в устройство задайте `DA_TEST_PROGID` и `DA_TEST_ITEM_ID`. Для DCOM добавьте `DA_TEST_HOST`. Повторите с `DA_TEST_SUBSCRIBE=1` на меняющемся теге.

```powershell
cargo test --locked -p opclook-backend --test da_live validate_pause_and_restore_in_a_new_group -- --ignored --nocapture
```

Сценарий выводит сведения о сервере и группе, сверяет тип и права после ValidateItems и AddItems, проверяет паузу с явным чтением из устройства и повторное подключение. Во втором подключении тест сам повторно запрашивает паузу, затем возобновляет наблюдение, читает значение и удаляет тег. Для проверки автоматического восстановления в GUI требуется отдельный опыт с разрывом связи.
