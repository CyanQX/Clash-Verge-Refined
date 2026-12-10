import { readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'

const [installerPath, ...extraArgs] = process.argv.slice(2)
if (!installerPath || extraArgs.length) {
  throw new Error('Usage: pnpm updater:refined <signed x64 setup.exe>')
}

const installer = resolve(installerPath)
const filename = basename(installer)
const config = JSON.parse(
  readFileSync(
    new URL('../src-tauri/tauri.conf.json', import.meta.url),
    'utf8',
  ),
)
const { version } = JSON.parse(
  readFileSync(new URL('../package.json', import.meta.url), 'utf8'),
)
if (!/^\d+\.\d+\.\d+$/.test(version) || config.version !== version) {
  throw new Error(
    'The application and Tauri bundle must share a stable version',
  )
}
if (!filename.endsWith(`_${version}_x64-setup.exe`)) {
  throw new Error('The installer name must match the configured x64 version')
}

const [feed] = config.plugins.updater.endpoints
const channel = /\/releases\/latest\/download\/latest\.json$/
if (!channel.test(feed)) {
  throw new Error(
    'The configured updater must target a GitHub Release manifest',
  )
}
const releases = feed.replace(channel, '/releases')
const signature = readFileSync(`${installer}.sig`, 'utf8').trim()
if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signature)) {
  throw new Error('The installer must have a Tauri updater signature')
}

const windows = {
  signature,
  url: `${releases}/download/v${version}/${encodeURIComponent(filename)}`,
}
const manifest = {
  version,
  notes: `[See the release notes](${releases}/tag/v${version})`,
  pub_date: new Date().toISOString(),
  platforms: { 'windows-x86_64': windows, 'windows-x86_64-nsis': windows },
}
const path = join(dirname(installer), 'latest.json')
writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`)
console.log(path)
