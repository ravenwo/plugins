/*
 * OrionQuests, a Discord quest utility
 * Copyright (c) 2026 nyxxbit
 * SPDX-License-Identifier: MIT
 */

/*
 * Orion on Raven, as a JavaScript catalog plugin. The engine and the /orion command are the ones
 * the Vencord plugin ships; host.ts stands in for the parts of Discord they talk to.
 */

import plugin from "../index";
import { FluxDispatcher, refreshQuests } from "./host";

declare const raven: any;

const [orion] = plugin.commands as any[];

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

raven.commands.register({
    name: orion.name,
    description: orion.description,
    options: orion.options.map(({ name, description, type, required, choices }: any) => ({
        name, description, type, required, ...(choices && { choices: choices.map(({ name, value }: any) => ({ name, value })) }),
    })),
    async execute(_text: string, ctx: any) {
        const args = Object.entries(ctx.options ?? {}).map(([name, value]) => ({ name, value }));
        // Nothing here pushes new quests to the engine, so a start reads the list again.
        if (!started) {
            await refresh();
            startPlugin();
        }
        if (ctx.options?.action === "start") await refresh();
        await orion.execute(args, { channel: { id: ctx.channelId } });
    },
});

for (const [event, handler] of Object.entries(plugin.flux ?? {})) FluxDispatcher.subscribe(event, handler as (event: any) => void);

raven.onUnload(() => { loaded = false; plugin.stop!(); });

// Auto Start needs the account id before startOrion() runs, so wait for the Discord session first.
// Without it the plugin starts at once and keeps asking for the quest list until the client answers.
// raven.discord rejects until the app has made a request of its own; an answer from Discord, even
// a refusal, ends the wait: /orion start asks again.
void (async () => {
    if (!plugin.settings.store.autoStart) startPlugin();
    while (loaded) {
        try { await refreshQuests(); break; } catch (e: any) { if (e?.status) break; }
        if (!loaded) return;
        await raven.sleep(5000);
    }
    startPlugin();
})();
