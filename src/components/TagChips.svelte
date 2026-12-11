<script lang="ts">
  import { tagColor } from '../lib/tags';
  import type { Tag } from '../lib/types';

  interface Props {
    tagIds: number[];
    tagsById: Map<number, Tag>;
    /** Chips shown before collapsing the rest into "+N". */
    max?: number;
  }

  let { tagIds, tagsById, max = Infinity }: Props = $props();

  // Ids of tags deleted since the model was loaded are skipped.
  const known = $derived(tagIds.map((id) => tagsById.get(id)).filter((t): t is Tag => t !== undefined));
  const hidden = $derived(known.slice(max));

  /** Tags listed in the tooltip, and where it sits on screen. */
  let tip = $state<{ tags: Tag[]; x: number; y: number; above: boolean } | null>(null);

  function show(target: HTMLElement, tags: Tag[]) {
    const r = target.getBoundingClientRect();
    // Flip above the chip when there is no room below.
    const above = r.bottom + 24 + tags.length * 20 > window.innerHeight;
    tip = { tags, x: r.left, y: above ? r.top - 4 : r.bottom + 4, above };
  }

  function showName(e: MouseEvent, tag: Tag) {
    const el = e.currentTarget as HTMLElement;
    // Only when the name is cut off; otherwise it is already readable.
    if (el.scrollWidth > el.clientWidth) show(el, [tag]);
  }

  // The tooltip is fixed on screen; scrolling would leave it behind its chip.
  $effect(() => {
    if (!tip) return;
    const hide = () => (tip = null);
    document.addEventListener('scroll', hide, { capture: true, once: true });
    return () => document.removeEventListener('scroll', hide, { capture: true });
  });

  /** Renders the node at the end of <body>: cards clip and transform their contents. */
  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return { destroy: () => node.remove() };
  }
</script>

<span class="chips">
  {#each known.slice(0, max) as tag (tag.id)}
    <span
      class="chip"
      style:--color={tagColor(tag.id)}
      role="note"
      onmouseenter={(e) => showName(e, tag)}
      onmouseleave={() => (tip = null)}>{tag.name}</span
    >
  {/each}
  {#if hidden.length > 0}
    <span
      class="chip more"
      role="note"
      onmouseenter={(e) => show(e.currentTarget as HTMLElement, hidden)}
      onmouseleave={() => (tip = null)}>+{hidden.length}</span
    >
  {/if}
</span>

{#if tip}
  <div
    class="tip"
    class:above={tip.above}
    style:left="{tip.x}px"
    style:top="{tip.y}px"
    use:portal
  >
    {#each tip.tags as tag (tag.id)}
      <div class="tip-row">
        <span class="dot" style:background={tagColor(tag.id)}></span>
        <span>{tag.name}</span>
      </div>
    {/each}
  </div>
{/if}

<style>
  .chips {
    display: flex;
    gap: 3px;
    min-width: 0;
    overflow: hidden;
  }

  .chip {
    flex: 0 1 auto;
    min-width: 0;
    padding: 1px 6px;
    border-radius: 8px;
    font-size: 10px;
    line-height: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    color: #fff;
    background: var(--color);
  }

  .chip.more {
    flex: none;
    background: var(--muted);
    cursor: default;
  }

  .tip {
    position: fixed;
    z-index: 30;
    max-width: 260px;
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--card);
    color: var(--text);
    font-size: 12px;
    box-shadow: 0 6px 20px #0004;
    pointer-events: none;
  }

  .tip.above {
    transform: translateY(-100%);
  }

  .tip-row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 1px 0;
    overflow-wrap: anywhere;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }
</style>
