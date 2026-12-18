<script lang="ts" module>
  // How far the list was scrolled, kept while a task's canvas is shown in its place.
  let scrolled = 0
</script>

<script lang="ts">
  // Every task of the board as a list of rows, grouped by how much each needs the user.
  // Within a group the rows are in the user's own order, which dragging a row changes.
  import { tick } from 'svelte'
  import { flip } from 'svelte/animate'
  import {
    attention,
    board,
    closeMenu,
    findTask,
    moveTask,
    saveTaskPosition,
  } from './board.svelte'
  import TaskRow from './TaskRow.svelte'

  let { onopen }: { onopen: (id: string) => void } = $props()

  const groupOf = (id: string) => attention(findTask(id)!)

  // The rows from top to bottom: by group, and within a group as the board has them. One
  // text, so that the rows are gone through again only when one changes place: the
  // managers' states are read anew many times a second while they work.
  const order = $derived(
    board.tasks
      .map((task) => ({ id: task.id, group: attention(task) }))
      .sort((a, b) => a.group - b.group)
      .map((task) => task.id)
      .join(' '),
  )
  const rows = $derived(order ? order.split(' ') : [])

  let list: HTMLElement
  let dragging = $state<string | null>(null)
  // Where the pointer went down, and whether it has left that place: a press that stays
  // there is a click, which opens the task.
  let pressedAt = 0
  let travelled = false
  let moved = false
  const CLICK_SLACK = 4

  function restore(node: HTMLElement) {
    node.scrollTop = scrolled
  }

  function onpointerdown(event: PointerEvent, id: string) {
    if (event.button !== 0 || (event.target as HTMLElement).closest('button')) return
    dragging = id
    pressedAt = event.clientY
    travelled = false
    moved = false
    list.setPointerCapture(event.pointerId)
  }

  // The dragged row takes the place of the row of its group that is nearest to the pointer.
  // It never leaves its group, which says what state its task is in. Rows are taken where
  // the page lays them out, not where they are while they glide into place.
  function onpointermove(event: PointerEvent) {
    if (!dragging) return
    travelled ||= Math.abs(event.clientY - pressedAt) > CLICK_SLACK
    const y = event.clientY - list.getBoundingClientRect().top + list.scrollTop
    const group = groupOf(dragging)
    let nearest = dragging
    let least = Infinity
    for (const row of list.querySelectorAll<HTMLElement>('[data-id]')) {
      const id = row.dataset.id!
      const away = Math.max(row.offsetTop - y, y - row.offsetTop - row.offsetHeight, 0)
      if (groupOf(id) === group && away < least) [nearest, least] = [id, away]
    }
    if (nearest === dragging) return
    moveTask(dragging, nearest)
    moved = true
  }

  function onpointerup() {
    if (dragging && moved) saveTaskPosition(dragging)
    else if (dragging && !travelled) onopen(dragging)
    dragging = null
  }

  // Enter opens the row's task; Alt with an arrow moves it one place within its group.
  async function onkeydown(event: KeyboardEvent, id: string) {
    const row = event.currentTarget as HTMLElement
    if (event.target !== row) return
    if (event.key === 'Enter') onopen(id)
    const step = event.altKey && { ArrowUp: -1, ArrowDown: 1 }[event.key]
    if (!step) return
    event.preventDefault()
    const neighbour = rows[rows.indexOf(id) + step]
    if (!neighbour || groupOf(neighbour) !== groupOf(id)) return
    moveTask(id, neighbour)
    saveTaskPosition(id)
    // A row that is put elsewhere in the page loses the focus.
    await tick()
    row.focus()
  }
</script>

<div
  class="tasks"
  role="list"
  bind:this={list}
  use:restore
  onpointerdown={(event) => (event.target as Element).closest('.more') || closeMenu()}
  {onpointermove}
  {onpointerup}
  onscroll={() => ((scrolled = list.scrollTop), closeMenu())}
>
  <div class="rows">
    {#each rows as id, index (id)}
      <div
        class="entry"
        class:apart={index > 0 && groupOf(id) !== groupOf(rows[index - 1])}
        data-id={id}
        role="listitem"
        animate:flip={{ duration: 200 }}
        onpointerdown={(event) => onpointerdown(event, id)}
      >
        <TaskRow {id} dragging={dragging === id} onkeydown={(event) => onkeydown(event, id)} />
      </div>
    {/each}
  </div>
</div>

<style>
  .tasks {
    /* Rows are measured from its top (`offsetTop`). */
    position: relative;
    height: 100%;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: var(--border) transparent;
    container-type: inline-size;
  }

  /* One set of columns for all rows: key, title, manager, progress, next item, queue, due
     date, menu. A column that no row fills takes no room. */
  .rows {
    display: grid;
    grid-template-columns: auto minmax(7rem, 5fr) auto auto minmax(0, 4fr) auto auto auto;
    row-gap: 6px;
    /* As wide as the board says, whether or not the list has a scrollbar. */
    width: var(--rows-width);
    padding: 2px 0 1rem;
  }

  .entry {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: subgrid;
  }

  /* The first row of a group stands apart from the group above. */
  .entry.apart {
    margin-top: 12px;
  }

  /* The next item is left out there (`TaskRow.svelte`), and its column with it. */
  @container (max-width: 900px) {
    .rows {
      grid-template-columns: auto minmax(7rem, 1fr) auto auto 0 auto auto auto;
    }
  }
</style>
