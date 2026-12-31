# SSHI 0.5.4

## Прямое соединение P2P

- SSHI устанавливает связь через выбранный публичный или частный relay. Если сеть позволяет, терминал, передача файлов и проброс портов автоматически переходят на прямой путь по UDP. При недоступности прямого пути данные идут через тот же relay.
- Для прямого соединения обновите клиент и получатель до 0.5.4. С узлом 0.5.3 соединение остаётся на relay. При поиске прямого пути участники могут узнать IP-адреса друг друга.
- В Linux и macOS оставьте сеанс открытым и выполните `sshi --transport "Мастерская"` во втором терминале того же пользователя. Подставьте имя своего профиля или Endpoint ID получателя. Команда показывает текущий путь (`direct` или `relay`), ожидание данных о пути (`pending`) либо отсутствие активного исходящего туннеля (`inactive`). Она не открывает новое соединение с получателем.
- После обновления работающий брокер или SSH-мастер может сохранить прежний маршрут. Обеспечьте запасной доступ к получателю, завершите передачи и старые сеансы, закройте SSH-сокеты и перезапустите службу или процесс `sshi serve`. Затем откройте новый сеанс.

## Direct peer-to-peer connections

- SSHI connects through the selected public or private relay. Terminals, file transfers and port forwarding automatically switch to direct UDP when the network permits it. The same relay carries traffic when a direct path is unavailable.
- Upgrade both the client and receiver to 0.5.4 for direct connections. A peer running 0.5.3 continues to use the relay. During direct path discovery, peers can learn each other’s IP addresses.
- On Linux and macOS, keep the session open and run `sshi --transport "Workshop"` in another terminal as the same user. Supply your profile name or the receiver’s Endpoint ID. The result shows the current path (`direct` or `relay`), a path that has yet to be reported (`pending`), or the absence of an active outgoing tunnel (`inactive`). The check does not connect to the receiver.
- A running broker or SSH control master can keep the previous route after an upgrade. Arrange backup access to the receiver before closing transfers, sessions and control sockets. Restart the receiving service or `sshi serve`, then open a new session.

[Руководство / Setup guide](https://github.com/gadmin2151/sshi/blob/v0.5.4/README.md)
