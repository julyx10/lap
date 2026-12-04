import { describe, expect, it } from 'vitest';
import {
  allFileInfoFields, cameraSettingsFieldApplies, cameraSettingsSelectionKey,
  defaultFileInfoFields, getVisibleEditableMetadataFields, normalizeFileInfoFields,
} from '@/shared/lib/fileInfoFields';

describe('file info fields', () => {
  it('normalizes unknown values against the canonical order', () => {
    expect(normalizeFileInfoFields(null)).toEqual(defaultFileInfoFields);
    expect(normalizeFileInfoFields(['location.map', 'file.name', 'unknown'])).toEqual([
      'file.name', 'location.map',
    ]);
    expect(normalizeFileInfoFields([])).toEqual([]);
  });

  it('matches camera settings by brand', () => {
    expect(cameraSettingsFieldApplies('filmSimulation', 'FUJIFILM X-T5', '')).toBe(true);
    expect(cameraSettingsFieldApplies('filmSimulation', 'Canon EOS R5', '')).toBe(false);
    expect(cameraSettingsFieldApplies('pictureStyle', 'Canon', '')).toBe(true);
    expect(cameraSettingsFieldApplies('clarity', 'Sony', '')).toBe(false);
    expect(cameraSettingsFieldApplies('unknown', 'Sony', 'value')).toBe(false);
    expect(cameraSettingsFieldApplies('unknown', '', 'value')).toBe(true);
    expect(cameraSettingsFieldApplies('unknown', 'Sony', ' ')).toBe(false);
  });

  it('maps camera source fields to the selection key', () => {
    expect(cameraSettingsSelectionKey('cameraSettings.filmSimulation')).toBe('cameraSettings.parameters');
    expect(cameraSettingsSelectionKey('file.name')).toBe('file.name');
  });

  it('returns visible metadata fields in normalized order', () => {
    expect(getVisibleEditableMetadataFields(['organization.comments', 'organization.e_title'])).toEqual([
      { key: 'e_title', label: 'file_info.detail_fields.title' },
      { key: 'comments', label: 'file_info.comment' },
    ]);
    expect(allFileInfoFields.length).toBeGreaterThan(20);
  });
});
