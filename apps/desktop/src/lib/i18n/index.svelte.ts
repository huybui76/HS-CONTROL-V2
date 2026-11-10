/**
 * The current language, as reactive state.
 *
 * Vietnamese is the default; the choice is remembered on the machine so an operator who
 * switched to English does not have to do it again every morning. The store is a rune, so
 * every component that reads `i18n.locale` re-renders when it changes.
 */

import { LOCALES, format, type Locale, type StringKey } from './strings';

const STORAGE_KEY = 'hs-control.locale';

function stored(): Locale {
  try {
    const value = globalThis.localStorage?.getItem(STORAGE_KEY);
    if (value === 'vi' || value === 'en') return value;
  } catch {
    // Private mode or a browser without storage: the default is fine.
  }
  return 'vi';
}

class I18n {
  locale = $state<Locale>(stored());

  set(locale: Locale): void {
    this.locale = locale;
    try {
      globalThis.localStorage?.setItem(STORAGE_KEY, locale);
    } catch {
      // Not being able to remember the choice is not a reason to fail.
    }
  }

  /** The text for `key`, with `values` substituted. */
  t(key: StringKey, values?: Record<string, string | number>): string {
    return format(LOCALES[this.locale][key], values);
  }
}

export const i18n = new I18n();

/** Shorthand for `i18n.t`, for use inside templates. */
export function t(key: StringKey, values?: Record<string, string | number>): string {
  return i18n.t(key, values);
}
