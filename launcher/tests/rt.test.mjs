import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'
import { advancedEngineFields, launchFields } from '../src/controls.ts'
import { LAUNCHER_LANGUAGES } from '../src/i18n.ts'

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8')

test('RT mode has a localized opt-in diagnostic switch', async () => {
  const field = launchFields.find(field => field.key === 'rt')
  assert.equal(field.control, 'select')
  assert.deepEqual(field.choices.map(([value]) => value), ['hardware', 'off'])
  assert.equal(advancedEngineFields.filter(key => key === 'rt').length, 1)
  for (const [code] of LAUNCHER_LANGUAGES) {
    if (code === 'en' || code === 'auto') continue
    const catalog = (await import('../src/locales/' + code + '.ts')).default
    for (const key of [field.label, field.description, ...field.choices.map(([, label]) => label)]) {
      assert.ok(catalog[key]?.trim(), code + ': ' + key)
    }
  }
})

test('RT configuration keeps hardware by default and forwards the saved mode', () => {
  const config = read('../src-tauri/src/config.rs')
  const environment = read('../src-tauri/src/process/environment.rs')
  assert.match(config, /rt: "hardware"\.into\(\)/)
  assert.match(config, /if !matches!\(config\.launch\.rt\.as_str\(\), "hardware" \| "off"\)/)
  assert.match(environment, /\.env\("LARP_RT", &launch\.rt\)/)
  assert.doesNotMatch(environment, /\.env\("LARP_RT", "hardware"\)/)
})
