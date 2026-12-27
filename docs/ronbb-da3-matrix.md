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

## Стенд DA 2 и DA 3

Для всех строк таблицы версия внешнего сервера, поддержка интерфейса и фактический ответ пока неизвестны. Обнаружение категории DA 3 через OPCEnum подтверждает только регистрацию категории. Для каждого сервера провести [проверку чтения и подписки](rune-rust-opc.md#чтение-с-отдельного-сервера-da) локально и через DCOM. Записать ProgID, версию, разрядность, ревизию клиента, параметры запроса, согласованные значения, HRESULT вызова и отдельных тегов. Если операция недоступна в SDK, отметить «вызов не отправлялся».

Для отдельной проверки без записи в устройство задайте `DA_TEST_PROGID` и `DA_TEST_ITEM_ID`. Для DCOM добавьте `DA_TEST_HOST`. Повторите с `DA_TEST_SUBSCRIBE=1` на меняющемся теге.

```powershell
cargo test --locked -p opclook-backend --test da_live validate_pause_and_restore_in_a_new_group -- --ignored --nocapture
```

Сценарий выводит сведения о сервере и группе, сверяет тип и права после ValidateItems и AddItems, проверяет паузу с явным чтением из устройства и повторное подключение. Во втором подключении тест сам повторно запрашивает паузу, затем возобновляет наблюдение, читает значение и удаляет тег. Для проверки автоматического восстановления в GUI требуется отдельный опыт с разрывом связи.
