import DOMPurify from 'dompurify'
import { marked } from 'marked'
import { highlight } from './highlight'

marked.use({
  renderer: {
    // Fenced code is highlighted in the language named on the fence.
    code({ text, lang }) {
      const language = lang?.trim().split(/\s+/)[0]
      return `<pre><code class="hljs">${highlight(text, language)}</code></pre>`
    },
  },
})

// Turns the manager's markdown into HTML that is safe to put in the page.
export function renderMarkdown(text: string): string {
  // `breaks` keeps single line breaks, which chat replies rely on.
  const html = marked.parse(text, { async: false, breaks: true, gfm: true })
  // No images: they would be fetched from wherever the text points.
  return DOMPurify.sanitize(html, { FORBID_TAGS: ['img'] })
}

const REMEMBERED = 1000
const rendered = new Map<string, string>()

// The same, for text that will be asked for again, such as the messages of a conversation
// each time it is reloaded.
export function renderMarkdownOnce(text: string): string {
  let html = rendered.get(text)
  if (html === undefined) {
    if (rendered.size >= REMEMBERED) rendered.clear()
    html = renderMarkdown(text)
    rendered.set(text, html)
  }
  return html
}
