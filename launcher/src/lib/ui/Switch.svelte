<script lang="ts">
  let {
    label,
    checked,
    disabled = false,
    onchange,
  }: { label: string; checked: boolean; disabled?: boolean; onchange: (value: boolean) => void } = $props()
</script>

<button
  type="button"
  role="switch"
  class="tog"
  class:on={checked}
  aria-checked={checked}
  aria-label={label}
  {disabled}
  onclick={() => onchange(!checked)}
></button>

<style>
  .tog {
    width: var(--switch-w);
    height: var(--switch-h);
    border-radius: var(--r-switch);
    background: var(--ui-switch-off);
    position: relative;
    cursor: pointer;
    flex: none;
    transition: background-color var(--dur-switch-bg) ease;
  }
  .tog::after {
    content: '';
    position: absolute;
    left: 3px;
    top: 3px;
    width: var(--switch-knob);
    height: var(--switch-knob);
    border-radius: var(--r-round);
    background: var(--switch-knob-bg);
    transition:
      transform var(--dur-switch-knob) var(--ease-out),
      background-color var(--dur-switch-bg) ease;
  }
  .on {
    background: var(--cream);
  }
  .on::after {
    transform: translateX(var(--switch-travel));
    background: var(--ink);
  }
  .tog:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
