<script lang="ts">
  import { goto } from "$app/navigation";
  import { page } from "$app/stores";
  import { login } from "$lib/api";
  import { i18n, t } from "$lib/i18n.svelte";

  const locale = $derived(i18n.locale);
  let password = $state("");
  let error = $state<string | null>(null);
  let busy = $state(false);

  async function onSubmit(event: Event) {
    event.preventDefault();
    error = null;
    busy = true;
    try {
      await login(password);
      const next = $page.url.searchParams.get("next");
      const target = next && next.startsWith("/") && !next.startsWith("//") ? next : "/";
      await goto(target);
    } catch (err: unknown) {
      error = err instanceof Error ? err.message : t("login.failed");
    } finally {
      busy = false;
    }
  }
</script>

<div class="login-page" data-locale={locale}>
  <form class="login-card" onsubmit={onSubmit}>
    <div class="login-brand">
      <span class="login-mark" aria-hidden="true">✦</span>
      <h1>Orbitry</h1>
    </div>
    <p class="login-hint">{t("login.hint")}</p>
    <label class="login-field">
      <span>{t("login.password")}</span>
      <input
        type="password"
        name="password"
        autocomplete="current-password"
        bind:value={password}
        disabled={busy}
        required
      />
    </label>
    {#if error}
      <p class="login-error" role="alert">{error}</p>
    {/if}
    <button class="btn primary login-submit" type="submit" disabled={busy || !password.trim()}>
      {busy ? t("login.signingIn") : t("login.submit")}
    </button>
  </form>
</div>

<style>
  .login-page {
    min-height: 100dvh;
    display: grid;
    place-items: center;
    padding: 24px 16px;
    background:
      radial-gradient(ellipse 80% 50% at 50% -10%, rgba(138, 164, 255, 0.18), transparent 55%),
      var(--bg);
  }
  .login-card {
    width: min(100%, 22rem);
    display: grid;
    gap: 0.85rem;
    padding: 1.4rem 1.25rem 1.25rem;
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    background: var(--card);
    box-shadow: var(--shadow);
  }
  .login-brand {
    display: flex;
    align-items: center;
    gap: 0.55rem;
  }
  .login-mark {
    color: var(--accent);
    font-size: var(--font-size);
  }
  .login-brand h1 {
    margin: 0;
    font-size: var(--font-size-title);
    font-weight: 600;
    letter-spacing: 0.02em;
  }
  .login-hint {
    margin: 0;
    color: var(--muted);
    font-size: var(--font-size-sm);
  }
  .login-field {
    display: grid;
    gap: 0.35rem;
    font-size: var(--font-size-sm);
  }
  .login-field input {
    height: 40px;
    border-radius: var(--radius);
    border: 1px solid var(--line-strong);
    background: var(--bg-soft);
    color: var(--text);
    padding: 0 0.75rem;
    font: inherit;
  }
  .login-error {
    margin: 0;
    color: var(--danger);
    font-size: var(--font-size-sm);
  }
  .login-submit {
    height: 40px;
    width: 100%;
    justify-content: center;
  }
</style>
