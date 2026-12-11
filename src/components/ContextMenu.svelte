<script lang="ts">
  import type { MenuItem } from '../lib/types';

  interface Props {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
  }

  let { x, y, items, onclose }: Props = $props();

  let menu: HTMLDivElement;
  let left = $state(0);
  let top = $state(0);
  /** Index of the item under keyboard focus, -1 for none. */
  let focused = $state(-1);

  // Keep the menu on screen: shift left at the right edge, open upwards at the bottom.
  $effect(() => {
    const r = menu.getBoundingClientRect();
    left = Math.max(4, Math.min(x, window.innerWidth - r.width - 4));
    top = y + r.height > window.innerHeight - 4 ? Math.max(4, y - r.height) : y;
  });

  function run(item: MenuItem) {
    if (item === 'separator' || item.disabled) return;
    onclose();
    item.run();
  }

  function move(step: number) {
    // With nothing focused, Down starts at the first item and Up at the last.
    let next = focused >= 0 ? focused : step > 0 ? items.length - 1 : 0;
    for (let i = 0; i < items.length; i++) {
      next = (next + step + items.length) % items.length;
      const item = items[next];
      if (item !== 'separator' && !item.disabled) {
        focused = next;
        return;
      }
    }
  }

  // Capture phase on window: runs before the grid's shortcuts, which it then blocks.
  $effect(() => {
    const onkey = (e: KeyboardEvent) => {
      e.stopPropagation();
      e.preventDefault();
      if (e.key === 'ArrowDown') move(1);
      else if (e.key === 'ArrowUp') move(-1);
      else if (e.key === 'Enter' && focused >= 0) run(items[focused]);
      else if (e.key === 'Escape' || e.key === 'Tab') onclose();
    };
    const onpointer = (e: PointerEvent) => {
      if (!menu.contains(e.target as Node)) onclose();
    };
    const close = () => onclose();
    window.addEventListener('keydown', onkey, { capture: true });
    window.addEventListener('pointerdown', onpointer, { capture: true });
    window.addEventListener('scroll', close, { capture: true });
    window.addEventListener('resize', close);
    window.addEventListener('blur', close);
    return () => {
      window.removeEventListener('keydown', onkey, { capture: true });
      window.removeEventListener('pointerdown', onpointer, { capture: true });
      window.removeEventListener('scroll', close, { capture: true });
      window.removeEventListener('resize', close);
      window.removeEventListener('blur', close);
    };
  });
</script>

<div
  class="menu"
  role="menu"
  tabindex="-1"
  bind:this={menu}
  style:left="{left}px"
  style:top="{top}px"
  oncontextmenu={(e) => e.preventDefault()}
>
  {#each items as item, i (i)}
    {#if item === 'separator'}
      <div class="separator" role="separator"></div>
    {:else}
      <button
        role="menuitem"
        class:danger={item.danger}
        class:focused={focused === i}
        disabled={item.disabled}
        onpointerenter={() => (focused = item.disabled ? -1 : i)}
        onclick={() => run(item)}
      >
        <span>{item.label}</span>
        {#if item.hint}<span class="hint">{item.hint}</span>{/if}
      </button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 25;
    min-width: 200px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--card);
    box-shadow: 0 8px 28px #0004;
    outline: none;
  }

  button {
    display: flex;
    justify-content: space-between;
    gap: 24px;
    width: 100%;
    padding: 4px 10px;
    border: none;
    border-radius: 5px;
    text-align: left;
  }

  button:hover,
  button.focused {
    background: var(--accent-soft);
  }

  button:disabled {
    color: var(--muted);
    opacity: 0.6;
    background: none;
    cursor: default;
  }

  .danger {
    color: var(--danger);
  }

  .hint {
    color: var(--muted);
  }

  .separator {
    height: 1px;
    margin: 4px 6px;
    background: var(--border);
  }
</style>
