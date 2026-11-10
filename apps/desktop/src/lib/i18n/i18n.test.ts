import { describe, expect, it } from 'vitest';
import { LOCALES, format } from './strings';

const keys = Object.keys(LOCALES.vi) as (keyof typeof LOCALES.vi)[];

describe('the locale files', () => {
  it('define the same keys', () => {
    expect(Object.keys(LOCALES.en).sort()).toEqual(keys.slice().sort());
  });

  it('never leave a string empty', () => {
    for (const locale of ['vi', 'en'] as const) {
      for (const key of keys) {
        expect(LOCALES[locale][key].trim(), `${locale}:${key}`).not.toBe('');
      }
    }
  });

  it('keep the same placeholders in both languages', () => {
    const placeholders = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort();
    for (const key of keys) {
      expect(placeholders(LOCALES.en[key]), key).toEqual(placeholders(LOCALES.vi[key]));
    }
  });
});

describe('format', () => {
  it('substitutes every placeholder', () => {
    expect(format('{a} of {b}', { a: 3, b: 12 })).toBe('3 of 12');
  });

  it('leaves an unknown placeholder visible instead of blanking it', () => {
    expect(format('RES {alive}/{known}', { alive: 1 })).toBe('RES 1/{known}');
  });

  it('returns the template untouched without values', () => {
    expect(format('no placeholders')).toBe('no placeholders');
  });
});
