use std::time::Duration;

use chrono::Utc;
use futures_util::StreamExt;
use lapin::options::{BasicAckOptions, BasicNackOptions};
use rust_gon_core::analytics::{hash_ip, ClickEvent, EventPublisher};
use rust_gon_infra::rabbitmq::{
    connect_and_declare, start_consumer, RabbitMqEventPublisher, RabbitTopology,
};
use uuid::Uuid;

fn isolated_topology() -> RabbitTopology {
    let id = Uuid::new_v4().simple().to_string();
    RabbitTopology {
        exchange: format!("test.events.{id}"),
        queue: format!("test.clicks.{id}"),
        routing_key: "click.recorded".to_string(),
        dlx: format!("test.dlx.{id}"),
        dlq: format!("test.clicks.dlq.{id}"),
    }
}

#[tokio::test]
async fn publish_and_consume_click_event_with_manual_ack() {
    let rabbitmq_url =
        std::env::var("RABBITMQ_URL").expect("RABBITMQ_URL must be set for RabbitMQ tests");
    let topology = isolated_topology();

    let (_conn, channel) = connect_and_declare(&rabbitmq_url, &topology)
        .await
        .expect("connect and declare topology");
    let publisher = RabbitMqEventPublisher::from_channel(channel.clone(), topology.clone());
    let mut consumer = start_consumer(&channel, &topology.queue, "test-consumer", 10)
        .await
        .expect("start consumer");

    let event = ClickEvent {
        event_id: Uuid::new_v4(),
        short_code: "0000001".into(),
        clicked_at: Utc::now(),
        ip_hash: Some(hash_ip("203.0.113.5", "test-salt")),
        user_agent: Some("rust-gon-test".into()),
        referer: Some("https://example.com".into()),
    };

    publisher
        .publish_click(&event)
        .await
        .expect("publish click event");

    let delivery = tokio::time::timeout(Duration::from_secs(5), consumer.next())
        .await
        .expect("timed out waiting for delivery")
        .expect("consumer stream ended")
        .expect("delivery error");

    let decoded: ClickEvent =
        serde_json::from_slice(&delivery.data).expect("deserialize ClickEvent");
    assert_eq!(decoded, event);

    delivery
        .ack(BasicAckOptions::default())
        .await
        .expect("ack delivery");
}

#[tokio::test]
async fn malformed_payload_nacked_without_requeue_routes_to_dlq() {
    let rabbitmq_url =
        std::env::var("RABBITMQ_URL").expect("RABBITMQ_URL must be set for RabbitMQ tests");
    let topology = isolated_topology();

    let (_conn, channel) = connect_and_declare(&rabbitmq_url, &topology)
        .await
        .expect("connect and declare topology");
    let publisher = RabbitMqEventPublisher::from_channel(channel.clone(), topology.clone());

    let mut main_consumer = start_consumer(&channel, &topology.queue, "main-consumer", 10)
        .await
        .expect("start main consumer");
    let mut dlq_consumer = start_consumer(&channel, &topology.dlq, "dlq-consumer", 10)
        .await
        .expect("start dlq consumer");

    let malformed = b"{not valid json";
    publisher
        .publish_raw(malformed)
        .await
        .expect("publish malformed payload");

    let main_delivery = tokio::time::timeout(Duration::from_secs(5), main_consumer.next())
        .await
        .expect("timed out waiting for main delivery")
        .expect("main stream ended")
        .expect("main delivery error");

    main_delivery
        .nack(BasicNackOptions {
            requeue: false,
            ..Default::default()
        })
        .await
        .expect("nack without requeue");

    let dlq_delivery = tokio::time::timeout(Duration::from_secs(5), dlq_consumer.next())
        .await
        .expect("timed out waiting for dlq delivery")
        .expect("dlq stream ended")
        .expect("dlq delivery error");

    assert_eq!(dlq_delivery.data, malformed);
    dlq_delivery
        .ack(BasicAckOptions::default())
        .await
        .expect("ack dlq delivery");
}
