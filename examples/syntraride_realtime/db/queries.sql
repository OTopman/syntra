-- name: FindOnlineDrivers :many
SELECT u.id, u.full_name, dp.plate_no, dp.vehicle, dp.rating
FROM users u
INNER JOIN driver_profiles dp ON dp.user_id = u.id
WHERE u.role = 'driver'
  AND u.deleted_at IS NULL
  AND dp.online = TRUE
  AND dp.rating >= :min_rating
ORDER BY dp.rating DESC
LIMIT :limit;

-- name: GetRideReceiptSummary :one?
SELECT r.id, r.pickup, r.dropoff, r.fare_cents, r.status, r.receipt_key,
       ru.full_name AS rider_name, du.full_name AS driver_name
FROM rides r
INNER JOIN users ru ON ru.id = r.rider_id
LEFT JOIN users du ON du.id = r.driver_id
WHERE r.id = :ride_id;

-- name: ListRidesByStatus :many
SELECT id, rider_id, driver_id, pickup, dropoff, fare_cents, status
FROM rides
WHERE status IN (:statuses)
  AND pickup ILIKE :pickup_filter
ORDER BY created_at DESC;

-- name: CountCompletedRevenue :one
SELECT COUNT(id) AS ride_count, COALESCE(SUM(fare_cents), 0) AS total_fare_cents
FROM rides
WHERE status = 'completed';
