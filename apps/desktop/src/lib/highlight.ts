import hljs from 'highlight.js/lib/common'

// File extensions whose language highlight.js knows under another name.
const BY_EXTENSION: Record<string, string> = { svelte: 'xml', vue: 'xml', html: 'xml', toml: 'ini' }

export function escapeHtml(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

// The language a file is written in, judged by its extension, if it is one that can be
// highlighted.
export function languageOf(path: string): string | undefined {
  const extension = path.split('.').pop()?.toLowerCase() ?? ''
  const language = BY_EXTENSION[extension] ?? extension
  return hljs.getLanguage(language) ? language : undefined
}

// Code as HTML with its syntax marked up; plain escaped text when the language is unknown.
export function highlight(code: string, language?: string): string {
  if (!language || !hljs.getLanguage(language)) return escapeHtml(code)
  return hljs.highlight(code, { language, ignoreIllegals: true }).value
}
