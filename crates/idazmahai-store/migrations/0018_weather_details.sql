-- Sky condition, feels-like temperature, humidity and wind per hour (core §12.4).
-- Nullable: rows fetched before this migration have none of them until the next sync.
ALTER TABLE weather_hourly ADD COLUMN sky TEXT
  CHECK (sky IN ('Clear','PartlyCloudy','Cloudy','Fog','Drizzle','Rain','Sleet','Snow','Thunderstorm'));
ALTER TABLE weather_hourly ADD COLUMN apparent_c TEXT;
ALTER TABLE weather_hourly ADD COLUMN humidity TEXT;
ALTER TABLE weather_hourly ADD COLUMN wind_kmh TEXT;
