# SSHI 0.5.3

## Выбор relay и повторные подключения

- На Linux и macOS команда `sshi relay public` выбирает европейский relay Iroh. Команда `sshi relay https://relay.example.org/` выбирает ваш сервер. Замените адрес своим. SSHI сохраняет выбор после успешной проверки. Параметр `--check` позволяет проверить доступность без записи.
- Для разового входа используйте `sshi public user@ID` или `sshi public "Мастерская"`. На получателе запустите `sshi public serve`. Обе стороны должны использовать один регион.
- В Linux, Windows и macOS добавлен выбор четырёх публичных регионов. Токены частного relay на эти узлы не передаются.
- Быстрые последовательные подключения могут использовать общий туннель в течение секунды простоя. Получатель проверяет доступ для каждого нового потока. Уменьшено число запросов SFTP и ускорена работа со списком профилей в GTK.

## Relay selection and faster reconnects

- On Linux and macOS, use `sshi relay public` for Europe or `sshi relay https://relay.example.org/` for your own server. Replace the example URL. SSHI saves a route only after a successful check. Add `--check` to test without saving.
- Use `sshi public user@ID` or `sshi public "Workshop"` for a single session and `sshi public serve` on the receiver. Select the same region on both computers.
- Linux, Windows and macOS offer four public regions. SSHI keeps private relay tokens off these hosts.
- Sequential connections can reuse the shared tunnel for one idle second. The receiver checks every new stream. SFTP needs fewer metadata requests, and GTK reuses unchanged profile cards.

[Руководство / Setup guide](https://github.com/gadmin2151/sshi/blob/v0.5.3/README.md)
