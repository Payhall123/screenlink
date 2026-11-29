'use strict';

// Resolves the native endpoint agent binary for tests/scripts.
// Override with AGENT_EXE=/path/to/screenlink-agent.exe

const path = require('node:path');
const fs = require('node:fs');

const release = path.join(__dirname, '..', 'agent-native', 'target', 'release', 'screenlink-agent.exe');
const debug = path.join(__dirname, '..', 'agent-native', 'target', 'debug', 'screenlink-agent.exe');

module.exports = process.env.AGENT_EXE || (fs.existsSync(release) ? release : debug);
