/*
 * Runs the built Raven catalog plugin in a bare realm like Raven's QuickJS sandbox:
 * no timers, no console, no AbortController, and every built-in frozen, globalThis included.
 * It gets `raven` as an argument, backed by a small quest server on a virtual clock.
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const bundlePath = process.env.ORION_RAVEN_BUNDLE;
assert.ok(bundlePath, "set ORION_RAVEN_BUNDLE to the built index.js");
const bundle = readFileSync(bundlePath, "utf8");

const VIDEO = "1001", GAME = "1002";

/** A plugin that writes to globalThis loses the write without an error, so the realm has to refuse it too. */
const FREEZE = `(function freeze(value) {
    if (Object(value) !== value || Object.isFrozen(value)) return;
    Object.freeze(value);
    freeze(Object.getPrototypeOf(value));
    for (const { value: v, get, set } of Object.values(Object.getOwnPropertyDescriptors(value))) [v, get, set].forEach(freeze);
})(globalThis)`;

function apiQuest(id, key, target, name, app = `90${id}`) {
    return {
        id, traffic_metadata_sealed: "sealed", user_status: null,
        config: {
            expires_at: "2099-01-01T00:00:00Z", messages: { quest_name: name },
            task_config_v2: { tasks: { [key]: { target, applications: [{ id: app }] } } },
            rewards_config: { rewards: [{ type: 4, orb_quantity: 700 }] },
        },
    };
}

function ravenHost(quests, options = {}) {
    let now = 0, userId = "42", lists = 0;
    const sleepers = [];
    const sent = [];
    const logs = [];
    const messages = [];
    const storage = new Map();
    let schema = {};
    let chosen = {};
    let command, unload = () => { }, switched = (_id) => { };
    let responseHook = null;
    const lastBeat = new Map();

    const reply = (status, body) => {
        const text = body === undefined ? "" : JSON.stringify(body);
        return {
            status, ok: status >= 200 && status < 300,
            text: () => text,
            json: () => body === undefined ? undefined : JSON.parse(text),
        };
    };
    const log = (level) => (...args) => { logs.push(`${level} ${args.map(a => typeof a === "string" ? a : JSON.stringify(a)).join(" ")}`); };

    const raven = {
        log: { debug: log("debug"), info: log("info"), warn: log("warn"), error: log("error") },
        sleep: (ms) => new Promise(wake => sleepers.push({ at: now + Math.min(ms, 3_600_000), wake })),
        storage: {
            get: key => storage.get(key),
            set: (key, value) => { storage.set(key, structuredClone(value)); },
            delete: key => { storage.delete(key); },
            keys: () => [...storage.keys()],
        },
        settings: {
            define(s) {
                schema = s;
                const values = {};
                for (const [key, spec] of Object.entries(s)) {
                    if (spec.type === "notice" || spec.type === "button") continue;
                    const initial = Object.prototype.hasOwnProperty.call(options.settings ?? {}, key) ? options.settings[key] : spec.default;
                    let value = spec.type === "select" ? String(initial) : initial;
                    Object.defineProperty(values, key, {
                        enumerable: true, configurable: true,
                        get: () => value,
                        set: next => {
                            value = spec.type === "select" ? String(next) : Boolean(next);
                            spec.onChange?.(value);
                        },
                    });
                }
                chosen = values;
                return values;
            },
        },
        commands: { register: c => { command = c; return () => { }; } },
        messages: { addLocal(channelId, content) { assert.equal(channelId, "7"); messages.push(content); return "1"; } },
        onAccountSwitch: fn => { switched = fn; },
        onUnload: fn => { unload = fn; },
        discord: {
            onResponse(filter, handler) { responseHook = { filter, handler }; return () => { }; },
            async me() {
                if (options.me) return options.me(now, userId);
                return { id: userId, username: "tester" };
            },
            async get(path) {
                if (path === "/quests/@me") {
                    lists++;
                    const status = options.list?.(now) ?? 200;
                    return reply(status, status < 300 ? {
                        quests: structuredClone(quests),
                        quest_enrollment_blocked_until: options.blockedUntil ?? null,
                        quest_access_suspended_until: options.suspendedUntil ?? null,
                    } : { message: "no" });
                }
                if (path === "/users/@me") return reply(200, options.me ? options.me(now, userId) ?? {} : { id: userId, username: "tester" });
                if (path === "/users/@me/channels") return reply(200, [{ id: "555" }]);
                if (path === "/users/@me/virtual-currency/balance") {
                    return options.balance ? reply(options.balance.status, options.balance.body) : reply(200, { balance: 1234 });
                }
                if (path.startsWith("/games?game_ids=")) return reply(200, [{ name: "A Game", executables: [{ os: "win32", name: "win64/listed.exe" }] }]);
                return reply(200, []);
            },
            async post(path, body) {
                sent.push({ path, body: structuredClone(body), at: now });
                const [, id, action] = path.match(/^\/quests\/(\d+)\/(.+)$/);
                const quest = quests.find(q => q.id === id);
                if (!quest) return reply(404, { message: "no quest" });
                const [key, task] = Object.entries(quest.config.task_config_v2.tasks)[0];
                if (action === "enroll" && options.enrollDelay) await raven.sleep(options.enrollDelay);
                if (action === "enroll" && options.retryAfter && sent.length === 1) return reply(429, { retry_after: options.retryAfter });
                if (action === "enroll") quest.user_status = { user_id: userId, quest_id: id, enrolled_at: "2026-12-27T00:00:00Z", completed_at: null, progress: {} };
                else if (action === "heartbeat" && options.heartbeat) return reply(options.heartbeat.status, options.heartbeat.body);
                else if (action === "claim-reward") return reply(200, { claimed_at: "2026-12-27T01:00:00Z" });
                else {
                    const value = action === "video-progress" ? body.timestamp : (quest.user_status.progress[key]?.value ?? 0) + (now - (lastBeat.get(id) ?? now)) / 1000;
                    lastBeat.set(id, now);
                    quest.user_status.progress = { [key]: { value: Math.min(task.target, value) } };
                    if (value >= task.target) quest.user_status.completed_at = "2026-12-27T01:00:00Z";
                }
                return reply(200, quest.user_status);
            },
            async delete() { return reply(200, {}); },
        },
    };

    const realm = vm.createContext(vm.constants.DONT_CONTEXTIFY);
    delete realm.console; delete realm.Intl; realm.queueMicrotask = queueMicrotask;
    vm.runInContext(FREEZE, realm);
    vm.runInContext("Function", realm)("raven", bundle)(raven);
    const settle = () => new Promise(resolve => { setImmediate(resolve); });
    async function run(ms) {
        const until = now + ms;
        for (let n = 0; n < 4; n++) await settle();
        for (;;) {
            const next = sleepers.sort((a, b) => a.at - b.at)[0];
            if (!next || next.at > until) break;
            sleepers.shift();
            now = next.at;
            next.wake();
            await settle();
        }
        now = until;
    }
    async function orion(action, quest) {
        const opts = { action, ...(quest !== undefined && { quest }) };
        const done = command.execute(action, { channelId: "7", currentUserId: null, options: opts, reply() { } });
        await run(2000);
        await done;
        return messages.at(-1) ?? "";
    }
    const switchTo = (id) => { userId = id; switched(id); };
    return {
        run, orion, sent, logs, schema, get command() { return command; }, switchTo,
        chosen: () => chosen, unload: () => unload(), lists: () => lists,
        hook: () => responseHook, quest: id => quests.find(q => q.id === id),
    };
}

test("header keeps the plugin desktop-only, off by default, and warns about the risk", () => {
    assert.match(bundle, /^\/\/ @description .*Warning.*Terms.*$/m);
    assert.match(bundle, /^\/\/ @version 4\.12\.0$/m);
    assert.match(bundle, /^\/\/ @author syntt_$/m);
    assert.match(bundle, /^\/\/ @permissions discord messages$/m);
    assert.match(bundle, /^\/\/ @platform desktop$/m);
    assert.match(bundle, /^\/\/ @enabled false$/m);
    assert.match(bundle, /SPDX-License-Identifier: MIT/);
    assert.match(bundle, /Copyright \(c\) 2026 Gabriel Bertolassi/);
});

test("a video and a game quest complete through the unchanged engine", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video"), apiQuest(GAME, "PLAY_ON_DESKTOP", 120, "A game")]);
    await host.run(1000);
    assert.match(await host.orion("start"), /start/i);
    await host.run(10 * 60_000);

    const to = (id, action) => host.sent.filter(r => r.path === `/quests/${id}/${action}`);
    assert.deepEqual(to(GAME, "enroll").map(r => r.body), [{ location: 11, is_targeted: false, metadata_sealed: null, traffic_metadata_sealed: "sealed" }]);
    assert.equal(to(VIDEO, "enroll").length, 1);
    assert.equal(to(VIDEO, "video-progress").at(-1).body.timestamp, 30);

    const beats = to(GAME, "heartbeat");
    assert.deepEqual(beats.map(b => b.body.terminal), [false, false, false, true], "beats until the target, then one terminal beat");
    assert.equal(beats[1].at - beats[0].at, 60_000);
    assert.equal(beats[0].body.application_id, `90${GAME}`);
    assert.equal(beats[0].body.executable_path, "win64/listed.exe");
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
    assert.deepEqual(host.logs.filter(l => l.startsWith("error")), []);
});

test("a quest accepted while its game is up is played by the same process", async () => {
    const first = apiQuest(GAME, "PLAY_ON_DESKTOP", 180, "A game"), second = apiQuest("1003", "PLAY_ON_DESKTOP", 180, "Same game", `90${GAME}`);
    first.user_status = { user_id: "42", quest_id: GAME, enrolled_at: "2026-12-27T00:00:00Z", completed_at: null, progress: {} };
    const host = ravenHost([first, second], { enrollDelay: 10_000 });
    await host.run(1000);
    await host.orion("start");
    await host.run(10 * 60_000);

    const beats = (id) => host.sent.filter(r => r.path === `/quests/${id}/heartbeat`);
    const accepted = host.sent.find(r => r.path === "/quests/1003/enroll").at + 10_000;
    assert.ok(beats(GAME)[0].at < accepted, "the game was already up");
    assert.ok(beats("1003")[0].at - accepted < 5000, "and the new quest did not wait for another one");
    assert.deepEqual([...new Set([...beats(GAME), ...beats("1003")].map(b => b.body.executable_path))].length, 1);
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
});

test("stopping takes the game down at once, and a restart within the minute keeps its own beats", async () => {
    const host = ravenHost([apiQuest(GAME, "PLAY_ON_DESKTOP", 900, "A game")]);
    await host.run(1000);
    await host.orion("start");
    await host.run(3 * 60_000 + 10_000);
    assert.match(await host.orion("status"), /A game/);
    await host.orion("stop");
    assert.equal(host.sent.at(-1).body.terminal, true);

    const stopped = host.sent.length;
    await host.orion("start");
    await host.run(2 * 60_000);
    assert.deepEqual(host.sent.slice(stopped).map(r => r.body.terminal), [false, false, false]);
    await host.orion("stop");
    const count = host.sent.length;
    await host.run(10 * 60_000);
    assert.equal(host.sent.length, count);
});

test("pause and resume work from the command with a quest target", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 60, "A video")]);
    await host.run(1000);
    await host.orion("start");
    await host.run(20_000);
    assert.match(await host.orion("status"), /A video/);
    assert.match(await host.orion("pause", "A video"), /Paused "A video"/);
    const count = host.sent.length;
    await host.run(120_000);
    assert.equal(host.sent.length, count);
    assert.match(await host.orion("resume", "A video"), /Resumed "A video"/);
    await host.run(180_000);
    assert.ok(host.sent.length > count);
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
});

test("switching accounts ends the run without a request as the new account", async () => {
    const host = ravenHost([apiQuest(GAME, "PLAY_ON_DESKTOP", 900, "A game")]);
    await host.run(1000);
    await host.orion("start");
    await host.run(60_000);
    const count = host.sent.length;
    assert.equal(host.sent.at(-1).body.terminal, false, "the game is running");
    host.switchTo("43");
    await host.run(10 * 60_000);
    assert.equal(host.sent.length, count);
});

test("the quest list is asked for until the client is ready, and an answer ends the wait", async () => {
    const early = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], { list(now) { if (now < 12_000) throw new Error("no request yet"); return 200; } });
    await early.run(60_000);
    assert.equal(early.lists(), 4);
    assert.match(await early.orion("start"), /start/i);

    const refused = ravenHost([], { list: () => 403 });
    await refused.run(60_000);
    assert.equal(refused.lists(), 1);
});

test("a refused heartbeat gives up with Discord's reason", async () => {
    const host = ravenHost([apiQuest(GAME, "PLAY_ON_DESKTOP", 900, "A game")], { heartbeat: { status: 401, body: { message: "Unauthorized", code: 40001 } } });
    await host.run(1000);
    await host.orion("start");
    await host.run(10 * 60_000);
    assert.ok(host.logs.some(l => l.includes("HTTP 401, code 40001, Unauthorized")), host.logs.join("\n"));
    assert.ok(host.logs.some(l => l.includes("Nothing left to run. 1 failed.")), host.logs.join("\n"));
});

test("a retry waits as long as Discord asked, past the hour one Raven sleep lasts", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], { retryAfter: 2.5 * 3600 });
    await host.run(1000);
    await host.orion("start");
    await host.run(3 * 3_600_000);
    const [first, second] = host.sent.filter(r => r.path === `/quests/${VIDEO}/enroll`);
    assert.ok(second.at - first.at >= 2.5 * 3_600_000, `retried after ${(second.at - first.at) / 3_600_000} h`);
});

test("nothing is accepted while Discord blocks new quests", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], { blockedUntil: "2099-01-01T00:00:00Z" });
    await host.run(1000);
    assert.match(await host.orion("start"), /1 quest\(s\) wait until/);
    await host.run(5 * 60_000);
    assert.deepEqual(host.sent, []);
});

test("an expired or missing account session never starts the engine", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], { me: () => null });
    await host.run(1000);
    await host.orion("start");
    assert.ok(host.logs.some(l => l.includes("current Discord user is unavailable")), host.logs.join("\n"));
    await host.run(5 * 60_000);
    assert.deepEqual(host.sent, []);
});

test("the command declares only what Raven accepts, and unloading stops the engine", async () => {
    const host = ravenHost([apiQuest(GAME, "PLAY_ON_DESKTOP", 900, "A game")]);
    assert.deepEqual(Array.from(host.command.options, o => [o.name, o.type, !!o.required]), [["action", "text", true], ["quest", "text", false]]);
    assert.ok(host.command.options[0].choices.every(c => c.name && c.value && !("label" in c)));
    await host.run(1000);
    await host.orion("start");
    await host.run(60_000);
    host.unload();
    const count = host.sent.length;
    assert.equal(host.sent.at(-1).body.terminal, true, "the game was running and came down");
    await host.run(10 * 60_000);
    assert.equal(host.sent.length, count);
});

test("the settings page warns, hides unsupported options, and stays safe to open", async () => {
    const other = `${VIDEO}1`;
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 60, "A video"), apiQuest(other, "WATCH_VIDEO", 60, "Another video")]);
    const specs = host.schema;
    assert.deepEqual(new Set(Object.values(specs).map(s => s.type)), new Set(["notice", "switch", "select"]));
    const notice = specs.warning;
    assert.equal(notice.type, "notice");
    assert.equal(notice.variant, "danger");
    assert.match(notice.title, /Warning/i);
    assert.match(notice.description, /Terms|risk/i);
    for (const hidden of ["achievementBypass", "hideActivity", "playSessionTail", "playSound"]) {
        assert.ok(!(hidden in specs), `${hidden} should not be shown or settable`);
    }
    for (const [key, spec] of Object.entries(specs)) {
        if (key === "warning") continue;
        assert.ok(typeof spec.title === "string" && spec.title.length > 0, `${key} title`);
        assert.ok(["switch", "select"].includes(spec.type), `${key} type`);
        if (spec.type === "select") {
            assert.equal(typeof spec.default, "string", `${key} default`);
            assert.ok(spec.options.length > 0 && spec.options.every(o => typeof o.value === "string" && typeof o.label === "string"), `${key} options`);
        }
    }
    assert.equal(specs.autoStart.default, false);
    assert.equal(specs.autoEnroll.default, true);
    assert.equal(specs.tryToClaimReward.default, false);
    assert.equal(specs.watchForEnrollments.default, false);
    assert.equal(specs.gameConcurrency.default, "1");
    assert.equal(specs.videoConcurrency.default, "2");

    await host.run(1000);
    await host.orion("start");
    await host.run(5 * 60_000);
    const beats = (id) => host.sent.flatMap((s, i) => s.path === `/quests/${id}/video-progress` ? [i] : []);
    const [a, b] = [beats(VIDEO), beats(other)];
    assert.ok(a.length && b.length, "both videos ran");
    assert.ok(a[0] < b.at(-1) && b[0] < a.at(-1), "the default of two videos at a time was lost");

    const store = host.chosen();
    store.videoConcurrency = "1";
    assert.equal(store.videoConcurrency, "1");
    assert.equal(specs.videoConcurrency.onChange, undefined);
});

test("response hooks for Discord's own quest requests do not break the engine", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")]);
    await host.run(1000);
    assert.ok(host.hook(), "the /quests/ response hook is registered");
    assert.match(host.hook().filter.pathPrefix, /^\/quests\/$/);
    host.hook().handler({
        method: "GET", path: "/quests/@me", status: 200,
        json: () => ({ quests: [apiQuest(GAME, "PLAY_ON_DESKTOP", 120, "Injected game")] }),
    });
    await host.orion("status");
    assert.ok(host.logs.filter(l => l.startsWith("error")).length === 0, host.logs.join("\n"));
});

test("a failed Orb balance read stays readable text", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], { balance: { status: 403, body: { message: "Forbidden" } } });
    await host.run(1000);
    const status = await host.orion("status");
    assert.match(status, /Balance: unavailable, Forbidden\./);
    assert.ok(!status.includes("[object Object]"), status);
});

test("Auto Start waits for the Discord session before it starts the engine", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 30, "A video")], {
        settings: { autoStart: true },
        list(now) { if (now < 12_000) throw new Error("no request yet"); return 200; },
    });
    await host.run(10_000);
    assert.ok(!host.logs.some(l => l.includes("Starting OrionQuests")), "not started before Discord answers");
    assert.deepEqual(host.sent, []);
    await host.run(120_000);
    assert.equal(host.lists(), 4);
    assert.ok(host.logs.some(l => l.includes("Starting OrionQuests")), host.logs.join("\n"));
    assert.ok(host.sent.some(r => r.path === `/quests/${VIDEO}/video-progress`));
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
    assert.deepEqual(host.logs.filter(l => l.startsWith("error")), []);
});

test("an activity quest heartbeats on the DM stream key", async () => {
    const host = ravenHost([apiQuest("1004", "PLAY_ACTIVITY", 30, "An activity", "777")]);
    await host.run(1000);
    await host.orion("start");
    await host.run(2 * 60_000);
    const beats = host.sent.filter(r => r.path === "/quests/1004/heartbeat");
    assert.ok(beats.length >= 3, `expected activity heartbeats, got ${beats.length}`);
    assert.equal(beats[0].body.stream_key, "call:555:42");
    assert.equal(beats[0].body.application_id, "777");
    assert.equal(beats.at(-1).body.terminal, true);
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
});

test("discord's own enrollment response wakes the watcher", async () => {
    const host = ravenHost([apiQuest(VIDEO, "WATCH_VIDEO", 20, "A video")], { settings: { watchForEnrollments: true } });
    await host.run(1000);
    assert.ok(!host.logs.some(l => l.includes("Starting OrionQuests")));
    const status = { user_id: "42", quest_id: VIDEO, enrolled_at: "2026-12-27T00:00:00Z", completed_at: null, progress: {} };
    host.quest(VIDEO).user_status = structuredClone(status);
    host.hook().handler({
        method: "POST", path: `/quests/${VIDEO}/enroll`, status: 200,
        json: () => structuredClone(status),
    });
    await host.run(120_000);
    assert.ok(host.logs.some(l => l.includes("Quest enrollment succeeded in Discord")), host.logs.join("\n"));
    assert.ok(host.sent.some(r => r.path === `/quests/${VIDEO}/video-progress`));
    assert.ok(host.logs.some(l => l.includes("All available quests are completed!")), host.logs.join("\n"));
});
