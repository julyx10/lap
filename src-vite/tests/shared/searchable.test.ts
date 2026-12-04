import { describe, expect, it } from 'vitest';
import { filterOptions, highlightSegments, normalizeQuery, optionLeafLabel } from '@/shared/lib/searchableOptions';
import {
  initialActiveIndex,
  isOptionSelected,
  moveActiveIndex,
  resolveActiveOption,
  resolveDisplayLabel,
  resolveSelectedOption,
} from '@/shared/lib/searchableSelectState';

const options = [
  { value: 1, label: 'Context|Parties|Cake' },
  { value: 2, label: 'Cake shop' },
  { value: 3, label: 'Party' },
  { value: 4, label: 'Canon › EOS R5' },
];

describe('searchable options', () => {
  it('extracts the leaf label', () => {
    expect(optionLeafLabel('Context|Parties|Cake')).toBe('Cake');
    expect(optionLeafLabel('Canon › EOS R5')).toBe('EOS R5');
    expect(optionLeafLabel('Plain')).toBe('Plain');
    expect(optionLeafLabel(null)).toBe('');
  });

  it('normalizes and ranks matches', () => {
    expect(normalizeQuery('  CAKE  ')).toBe('cake');
    expect(filterOptions(options, 'cake').map((o) => o.value)).toEqual([1, 2]);
    expect(filterOptions(options, 'eos').map((o) => o.value)).toEqual([4]);
    expect(filterOptions(options, '').length).toBe(4);
    expect(filterOptions(options, 'cake', 1)).toHaveLength(1);
  });

  it('highlights the first case-insensitive match', () => {
    expect(highlightSegments('Canon EOS R5', 'eos')).toEqual([
      { text: 'Canon ', match: false },
      { text: 'EOS', match: true },
      { text: ' R5', match: false },
    ]);
    expect(highlightSegments('Canon', 'xyz')).toEqual([{ text: 'Canon', match: false }]);
  });

  it('resolves selection and display label', () => {
    expect(resolveSelectedOption(options, 2)?.label).toBe('Cake shop');
    expect(resolveSelectedOption(options, null)).toBeNull();
    expect(isOptionSelected(2, '2')).toBe(true);
    expect(isOptionSelected(2, null)).toBe(false);
    expect(resolveDisplayLabel(options[0], 1, 'placeholder')).toBe('Context|Parties|Cake');
    expect(resolveDisplayLabel(null, 7, 'placeholder')).toBe('7');
    expect(resolveDisplayLabel(null, null, 'placeholder')).toBe('placeholder');
  });

  it('moves and clamps the active row', () => {
    expect(moveActiveIndex(0, 1, 4)).toBe(1);
    expect(moveActiveIndex(3, 1, 4)).toBe(3);
    expect(moveActiveIndex(0, -1, 4)).toBe(0);
    expect(moveActiveIndex(0, 1, 0)).toBe(0);
    expect(initialActiveIndex(options, 3)).toBe(2);
    expect(initialActiveIndex(options, null)).toBe(0);
    expect(resolveActiveOption(options, 99)?.value).toBe(4);
    expect(resolveActiveOption([], 0)).toBeNull();
  });
});
