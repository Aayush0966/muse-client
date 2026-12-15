# System monitor

`{"type":"system_monitor","view":"overview","every":2}` shows real readings of this computer from the app. It refreshes only while on screen and the window is visible, and says when data is live, from earlier, or unavailable. Never write numbers into it yourself, and never describe a reading as live unless the widget is showing it.

`view`: overview | cpu | memory | gpu | disk | storage | battery | network | processes | apps | info | services | temps.

- `every` seconds (1–60), `count` rows for process lists, `history` points kept for traces, `sort` cpu|memory|name, `mounts:["/","/home"]` to limit disks, `kill:false` to hide Stop buttons.
- Linux today. A reading a machine lacks (no battery, no GPU stats) says so; the overview leaves out missing battery and sensors.
- Stop on a process asks for approval and shows the exact command. It works only in Work mode.

One monitor per question is enough. For "why is my computer slow", use `overview` then `processes`. For "how full is my disk", `storage`.
