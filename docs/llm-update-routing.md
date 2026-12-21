# Карта изменений клиента

| Задача | Сначала проверить | Ответственный код |
|---|---|---|
| Поведение окна | Rune и Rune Kit | `src/rune_ui` |
| Состояние интерфейса и команды | Модель сессии и ключ строки | `src/app` |
| Изменение протокола команд | Совместимость с CLI и GUI | `crates/contract` |
| Сроки и повторное чтение | Поколение соединения и очередь запросов | `crates/engine` |
| OPC UA | Клиент async-opcua | `crates/backend/src/bff/ua` |
| OPC DA | API Ronbb и обработка ошибок элемента | `crates/backend/src/bff/da.rs`, `da/`, `da_read.rs`, `da_subscription.rs` |
| Маршруты | Выбор адаптера и граница привилегий | `crates/backend/src/da_route.rs`, `nethelper` |

[Описание архитектуры](rune-rust-opc.md) · [Проверки](test-matrix.md) · [Историческая карта](archive/llm-update-routing.md)
