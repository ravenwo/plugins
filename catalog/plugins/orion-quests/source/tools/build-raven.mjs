/*
 * OrionQuests, a Discord quest utility
 * Copyright (c) 2026 nyxxbit
 * SPDX-License-Identifier: MIT
 */

/*
 * Bundles Orion for Raven as one JavaScript catalog plugin.
 *
 *   node tools/build-raven.mjs [outfile]
 */

import { execSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const out = process.argv[2] ?? join(root, "orion-raven.js");
const description = "Completes Discord Quests (game, video, activity). Warning: this breaks Discord's Terms and can get quests locked or your account restricted.";
const version = readFileSync(join(root, "index.tsx"), "utf8").match(/PLUGIN_VERSION = "v([\d.]+)"/)[1];

const vencord = ["@api/Commands", "@api/DataStore", "@api/Settings", "@api/UserSettings", "@utils/Logger", "@utils/types", "@webpack", "@webpack/common"];
const defines = { IS_DISCORD_DESKTOP: true, IS_VESKTOP: false, "VencordNative.pluginHelpers.OrionQuests": "undefined" };

const bundle = execSync([
    "npx --yes esbuild@0.28.2 raven/index.ts --bundle --format=iife --target=es2020 --log-level=warning",
    ...vencord.map(name => `--alias:${name}=./raven/host.ts`),
    "--inject:./raven/globals.ts",
    ...Object.entries(defines).map(([name, value]) => `--define:${name}=${value}`),
].join(" "), { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 });

const license = `/*
 * OrionQuests, a Discord quest utility
 * Copyright (c) 2026 Gabriel Bertolassi (nyxxbit)
 * Raven port: Copyright (c) 2026 Raven contributors
 * SPDX-License-Identifier: MIT
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */
`;

const plugin = `// @description ${description}
// @version ${version}
// @author syntt_
// @permissions discord messages
// @platform desktop
// @enabled false
${license}${bundle}`;
writeFileSync(out, plugin);
console.log(`${out} v${version}, ${(plugin.length / 1024).toFixed(0)} KB`);
