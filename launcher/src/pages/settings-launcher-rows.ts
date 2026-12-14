import { createDesktopShortcut, removeDesktopShortcut, type CreateShortcutResult, type RemoveShortcutResult } from '../api/launcherShell'
import { flashSaved, setNotice } from '../feedback'
import { t } from '../i18n'
import { saveConfig } from '../persistence'
import { el, tx } from '../render'
import { state } from '../state'
import { esc, renderSwitch } from '../ui'
import { views } from '../views'

let savingWindowState: boolean | undefined
let editingShortcut = false
let shortcutError: typeof state.notice

export function renderLauncherRows(): string {
  const checked = savingWindowState ?? state.config.rememberWindowState ?? true
  const disabled = editingShortcut ? ' disabled' : ''
  const { boot, config } = state
  return `
    <div class="setting-row">
      <div class="setting-info">
        <span class="setting-label">VODKA Optimized</span>
        <p class="setting-desc">Upstream <bdi>v${esc(boot?.appVersion ?? "")}</bdi> · Build ID <bdi>${esc(boot?.buildId ?? "")}</bdi></p>
        ${boot?.commitSha ? `<p class="setting-desc">SHA <bdi>${esc(boot.commitSha)}</bdi></p>` : ''}
      </div>
    </div>
    <div class="setting-row">
      <div class="setting-info">
        <label class="setting-label" for="profiler-mode">${tx('Performance profiler')}</label>
        <p class="setting-desc">${tx('Press Ctrl+Shift+F11 in the game to start or stop recording. F9 shows its status.')}</p>
      </div>
      <div class="setting-control-cell">
        <select id="profiler-mode" class="select-native" data-profile-mode="1">
          ${(['off', 'standard', 'advanced'] as const).map(mode => `<option value="${mode}"${(config.launch?.profileMode ?? 'off') === mode ? ' selected' : ''}>${mode.toUpperCase()}</option>`).join('')}
        </select>
        <select class="select-native" data-profile-seconds="1" aria-label="${tx('Benchmark duration')}">
          ${[30, 60, 120, 300].map(seconds => `<option value="${seconds}"${(config.launch?.profileSeconds ?? 60) === seconds ? ' selected' : ''}>${seconds} s</option>`).join('')}
        </select>
        <button type="button" class="btn sm" data-action="open-benchmarks">${tx('Open benchmark reports')}</button>
      </div>
    </div>
    <div class="setting-row">
      <div class="setting-info"><span class="setting-label">${tx('Import from VODKA or LarpCity')}</span></div>
      <div class="setting-control-cell">
        <button type="button" class="btn sm" data-optimized-import="settings">${tx('Copy Settings.ini')}</button>
        <button type="button" class="btn sm" data-optimized-import="bindings">${tx('Copy Bindings.ini')}</button>
        <button type="button" class="btn sm" data-optimized-import="launcher">${tx('Copy launcher preferences')}</button>
        <button type="button" class="btn sm" data-optimized-import="cache">${tx('Copy compatible cache')}</button>
      </div>
    </div>
    <div class="setting-row" data-row-key="rememberWindowState">
      <div class="setting-info">
        <label class="setting-label" for="launcher-rememberWindowState">${tx('Remember window size and maximized state')}</label>
      </div>
      <div class="setting-control-cell">
        ${renderSwitch('launcher', 'rememberWindowState', 'Remember window size and maximized state', checked, savingWindowState !== undefined)}
      </div>
    </div>
    ${state.boot?.platform?.shortcut === false ? '' : `<div class="setting-row" data-row-key="desktopShortcut">
      <div class="setting-info">
        <span class="setting-label" id="shortcut-label">${tx('Desktop shortcut')}</span>
        <p class="setting-desc">${tx('One click starts the game with these settings, without opening the launcher.')}</p>
      </div>
      <div class="setting-control-cell shortcut-actions" role="group" aria-labelledby="shortcut-label">
        <button type="button" class="btn sm" id="shortcut-create" data-shortcut="create"${disabled}>${tx('Create shortcut')}</button>
        <button type="button" class="btn sm ghost" id="shortcut-remove" data-shortcut="remove"${disabled}>${tx('Remove shortcut')}</button>
      </div>
    </div>`}`
}

export async function setWindowPreference(input: HTMLInputElement, value = input.checked): Promise<void> {
  if (state.updateInstalling || savingWindowState !== undefined) return
  savingWindowState = value
  input.disabled = true
  try {
    await saveConfig(undefined, { key: 'rememberWindowState', value }, async () => {
      // The row may have been rebuilt by search or a background refresh.
      const current = el<HTMLInputElement>('launcher-rememberWindowState') ?? input
      await setWindowPreference(current, value)
      views.refreshSettingsViewPreservingFocus()
    })
    flashSaved(t('Saved'))
  } catch {
    // The shared queue reports the error and leaves the committed value intact.
  } finally {
    savingWindowState = undefined
    const current = el<HTMLInputElement>('launcher-rememberWindowState')
    if (current) {
      current.checked = state.config.rememberWindowState ?? true
      current.disabled = false
      if (document.activeElement === document.body) current.focus({ preventScroll: true })
    }
  }
}

function shortcutMessage(result: CreateShortcutResult | RemoveShortcutResult): string {
  switch (result) {
    case 'created': return t('Shortcut "VODKA" created on the desktop')
    case 'updated': return t('Shortcut "VODKA" updated on the desktop')
    case 'removed': return t('Desktop shortcut removed')
    case 'absent': return t('No quick-play shortcut found')
  }
}

export async function editShortcut(action: string, flush: () => Promise<void>): Promise<void> {
  if (state.boot?.platform?.shortcut === false || editingShortcut || state.updateInstalling || (action !== 'create' && action !== 'remove')) return
  const revision = state.updateRevision
  const disable = (disabled: boolean) => {
    editingShortcut = disabled
    for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-shortcut]')) btn.disabled = disabled
  }
  disable(true)
  el('shortcut-toast')?.remove()
  if (shortcutError && state.notice === shortcutError) setNotice()
  try {
    if (action === 'create') await flush()
    if (state.updateInstalling || revision !== state.updateRevision) return
    const result = await (action === 'create' ? createDesktopShortcut() : removeDesktopShortcut())
    const toast = document.createElement('div')
    toast.id = 'shortcut-toast'
    toast.setAttribute('role', 'status')
    document.body.append(toast)
    toast.textContent = shortcutMessage(result)
    window.setTimeout(() => toast.remove(), 3200)
  } catch (error) {
    setNotice(error, true)
    shortcutError = state.notice
    el('notice')?.scrollIntoView({ block: 'nearest' })
  } finally {
    disable(false)
    if (document.activeElement === document.body) el('shortcut-' + action)?.focus({ preventScroll: true })
  }
}
