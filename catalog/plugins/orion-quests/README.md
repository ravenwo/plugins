# Orion Quests

**Warning: automating Discord Quests breaks Discord's Terms of Service. It can get quests locked, remove rewards, or restrict or suspend your account. Use it at your own risk, and only on an account you can afford to lose.**

Raven port of [OrionQuests](https://github.com/nyxxbit/discord-quest-completer) v4.12.0 by nyxxbit (MIT), built from commit `264351f`. It uses Discord's own Quest API through Raven to accept quests, report video progress, and send game and activity heartbeats.

The plugin header sets `@enabled false`, so it loads off by default. Auto Start is off, so even when the plugin is loaded it does not run quests until you press **Start** in its settings or turn Auto Start on. Auto Enroll is on, reward auto-claim is off, and watching for accepted quests is off.

**Raven 0.3.13 and older:** the catalog installer turns a newly installed plugin on even when its header says `@enabled false`, and saves that choice. Turn **Orion Quests** off in Raven Settings → Plugins after installing if you want it off. With Auto Start off it still does not run quests until you press **Start** in its settings or turn on Watch for enrollments.

## Requirements

- Raven on the official Discord desktop app.
- Permissions: `discord` (read and write Discord API as you) and `messages`.

## Use

Open Raven Settings → Plugins → Orion Quests and press **Start**. It reads the quest list, accepts and runs the quests it can handle, and shows a short message with the result. Turn on **Auto start** in the same page to start the engine when the plugin loads.

Raven's plugin slash-command handling can crash Discord on this build, so Orion does not register a `/orion` command. Use the **Start** button in its settings instead. To stop the engine, turn the plugin off or press **Reload** in its settings.

## Settings

- **Start**: start the engine now and show the result.
- **Auto start**: start the engine when the plugin loads. Off by default.
- **Auto enroll**: accept quests with Discord's API before running them. On by default. Turn it off to run only quests you accepted yourself.
- **Orb quests only**: skip quests that pay no Orbs.
- **Watch for enrollments**: start the engine when you accept a quest while it is idle. Off by default. This can start the engine while you are away from the keyboard.
- **Try to claim reward**: claim rewards automatically when a quest completes. Off by default; claiming can trigger a captcha.
- **Game concurrency** and **Video concurrency**: how many game or video tasks run at once. Changing a lane's value applies after that lane drains.
- **Verbose logging**: raise debug messages to info level.

The achievement OAuth bypass, game activity hiding, completion sounds, and play-session tail from the Vencord plugin are not available in this port.

## Limits

- Handles game, video, and activity quests. `STREAM_ON_DESKTOP` quests cannot complete because they need a real Go Live stream.
- Achievement quests cannot complete because the Discord Says OAuth bypass is disabled. The option is hidden and fixed off.
- Activity heartbeats need an existing DM channel. This path is implemented but was not tested against a live activity quest.
- Game heartbeats use Discord's game metadata endpoint for the executable name. There is no game status shown in Discord, and no running-game store spoof.
- Uninstalling or disabling the plugin stops the engine and sends the terminal game heartbeat.

## Port source

`source/` holds the Raven host adapter, build script, and sandbox test that are not part of upstream. To rebuild `index.js` from upstream commit `264351f`: copy `source/raven` to the upstream root, `source/tools/build-raven.mjs` to upstream `tools/`, and `source/tests/raven.test.mjs` to upstream `tests/`. Run `node tools/build-raven.mjs <outfile>`, then run the test with `ORION_RAVEN_BUNDLE=<outfile> node --test tests/raven.test.mjs`.

## License

MIT. OrionQuests copyright (c) 2026 Gabriel Bertolassi (nyxxbit). Raven port by Raven contributors. The full MIT notice is in `index.js`.
