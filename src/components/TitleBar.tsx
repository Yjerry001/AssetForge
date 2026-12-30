import { useEffect, useState } from 'react'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { ChevronRight, Plus, Sparkles } from 'lucide-react'

type BarProps = {
  page: string
  context?: string
  busy: boolean
  openCommands: () => void
  addLibrary: () => void
}

function WindowButtons() {
  const [maximized, setMaximized] = useState(false)
  const [error, setError] = useState('')
  const native = isTauri()

  useEffect(() => {
    if (!native) return
    const current = getCurrentWindow()
    let active = true
    let frame = 0
    let generation = 0

    // Keep the restore glyph correct after a double click, snapping or a monitor change.
    function sync() {
      cancelAnimationFrame(frame)
      const revision = ++generation
      frame = requestAnimationFrame(() => {
        void current.isMaximized().then(value => {
          if (active && revision === generation) setMaximized(value)
        }).catch(() => {})
      })
    }
    sync()
    window.addEventListener('resize', sync)
    window.addEventListener('focus', sync)
    return () => {
      active = false
      cancelAnimationFrame(frame)
      window.removeEventListener('resize', sync)
      window.removeEventListener('focus', sync)
    }
  }, [native])

  async function run(action: 'minimize' | 'toggleMaximize' | 'close') {
    if (!native) return
    setError('')
    try {
      const current = getCurrentWindow()
      await current[action]()
      if (action === 'toggleMaximize') setMaximized(await current.isMaximized())
    } catch {
      setError('窗口操作失败，请重试')
    }
  }

  if (!native) return null
  const toggle = maximized ? '还原' : '最大化'
  return (
    <div className="window-buttons" data-tauri-drag-region="false" role="group" aria-label="窗口操作">
      {error && <span className="window-error" role="alert">{error}</span>}
      <button type="button" data-action="minimize" aria-label="最小化" title="最小化" onClick={() => void run('minimize')}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8.5h11"/></svg>
      </button>
      <button type="button" data-action="maximize" aria-label={toggle} title={toggle} onClick={() => void run('toggleMaximize')}>
        <svg viewBox="0 0 16 16" aria-hidden="true">
          {maximized
            ? <><path d="M5 4V2.5h8.5V11H12"/><rect x="2.5" y="5.5" width="8" height="8" rx="1"/></>
            : <rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/>}
        </svg>
      </button>
      <button type="button" data-action="close" aria-label="关闭窗口" title="关闭窗口 (Alt+F4)" onClick={() => void run('close')}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m3 3 10 10M13 3 3 13"/></svg>
      </button>
    </div>
  )
}

function Wordmark() {
  return (
    <div className="wordmark">
      <svg viewBox="0 0 36 36" width="32" height="32" aria-hidden="true">
        <path fill="#cfc6ff" d="M18 1.5 33 10l-6 3.4L18 8.3l-9 5.1L3 10z"/>
        <path fill="#9680ff" d="m3 12.3 6 3.4v6.6l8 4.6v7L3 25.8z"/>
        <path fill="#7753ea" d="m33 12.3-6 3.4v6.6l-8 4.6v7l14-8.1z"/>
        <path fill="#b6a6ff" d="m18 10.7 7 4-7 4-7-4z"/>
        <path fill="#8e71f4" d="m11 14.7 7 4v6.5l-7-4z"/>
        <path fill="#6846d2" d="m25 14.7-7 4v6.5l7-4z"/>
      </svg>
      <span>AssetForge</span>
    </div>
  )
}

// A modal dialog makes the rest of the document inert. Keep the window controls
// in its top layer so that the user can still move or minimize the whole window.
export function DialogTitleBar({ title }: { title: string }) {
  if (!isTauri()) return null
  return (
    <div className="titlebar dialog-titlebar" data-tauri-drag-region="deep">
      <div className="title-context"><Wordmark/><strong>{title}</strong></div>
      <WindowButtons/>
    </div>
  )
}

export default function TitleBar({ page, context, busy, openCommands, addLibrary }: BarProps) {
  const [focused, setFocused] = useState(() => document.hasFocus())
  useEffect(() => {
    const update = () => setFocused(document.hasFocus())
    window.addEventListener('focus', update)
    window.addEventListener('blur', update)
    return () => {
      window.removeEventListener('focus', update)
      window.removeEventListener('blur', update)
    }
  }, [])

  return (
    <header className="titlebar" data-focused={focused} data-tauri-drag-region="deep">
      <div className="title-context">
        <Wordmark/>
        <strong>{page}</strong>
        {context && <><ChevronRight size={13} aria-hidden="true"/><span title={context}>{context}</span></>}
      </div>
      <button type="button" className="command-trigger" data-tauri-drag-region="false"
        onClick={openCommands} aria-label="打开 AI 命令" aria-keyshortcuts="Control+K" aria-haspopup="dialog">
        <Sparkles aria-hidden="true"/>
        <span>AI 命令</span>
        <kbd>Ctrl K</kbd>
      </button>
      <div className="title-actions">
        <button type="button" className="primary add-library" data-tauri-drag-region="false"
          onClick={addLibrary} disabled={busy}><Plus aria-hidden="true"/>添加资产库</button>
        <WindowButtons/>
      </div>
    </header>
  )
}
