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
</script>

<span class="chips">
  {#each known.slice(0, max) as tag (tag.id)}
    <span class="chip" style:--color={tagColor(tag.id)} title={tag.name}>{tag.name}</span>
  {/each}
  {#if known.length > max}
    <span class="chip more" title={known.slice(max).map((t) => t.name).join(', ')}>+{known.length - max}</span>
  {/if}
</span>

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
  }
</style>
