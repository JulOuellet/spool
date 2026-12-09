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
