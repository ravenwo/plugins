/*
 * OrionQuests, a Discord quest utility
 * Copyright (c) 2026 nyxxbit
 * SPDX-License-Identifier: MIT
 */

/*
 * Orion on Raven, as a JavaScript catalog plugin. The engine is the one the Vencord plugin
 * ships; host.ts stands in for the parts of Discord it talks to. Raven's slash commands crash
 * Discord on this build, so the engine starts from a Start button in the plugin settings.
 */

import plugin from "../index";
import { FluxDispatcher, refreshQuests, setStartButton } from "./host";

declare const raven: any;

let loaded = true;
let started = false;

function startPlugin(): void {
    if (started || !loaded) return;
    started = true;
    plugin.start!();
}

function refresh(): Promise<void> {
    return refreshQuests().catch(e => raven.log.warn(`Could not read the quest list: ${e?.message ?? e}`));
}

function tell(message: string): void {
    raven.log.info(`[OrionQuests] ${message}`);
    raven.ui?.toast?.(message);
}

setStartButton(() => {
    void (async () => {
        if (!loaded) return;
        startPlugin();
        // Nothing here pushes new quests to the engine, so read the list first.
        await refresh();
        if (!loaded) return;
        tell(await plugin.controlEngine("start"));
    })().catch((e: any) => tell(`Could not start: ${e?.message ?? e}`));
});

for (const [event, handler] of Object.entries(plugin.flux ?? {})) FluxDispatcher.subscribe(event, handler as (event: any) => void);

raven.onUnload(() => { loaded = false; plugin.stop!(); });

// Auto Start needs the account id before startOrion() runs, so wait for the Discord session first.
// Without it the plugin starts at once and keeps asking for the quest list until the client answers.
// raven.discord rejects until the app has made a request of its own; an answer from Discord, even
// a refusal, ends the wait: the Start button asks again.
void (async () => {
    if (!plugin.settings.store.autoStart) startPlugin();
    while (loaded) {
        try { await refreshQuests(); break; } catch (e: any) { if (e?.status) break; }
        if (!loaded) return;
        await raven.sleep(5000);
    }
    startPlugin();
})();
