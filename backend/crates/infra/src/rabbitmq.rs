use async_trait::async_trait;
use lapin::options::{
    BasicConsumeOptions, BasicPublishOptions, BasicQosOptions, ExchangeDeclareOptions,
    QueueBindOptions, QueueDeclareOptions,
};
use lapin::types::{AMQPValue, FieldTable, ShortString};
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties, Consumer, ExchangeKind};
use rust_gon_core::analytics::{ClickEvent, EventPublisher, PublishError};

pub const EVENTS_EXCHANGE: &str = "rust_gon.events";
pub const CLICK_QUEUE: &str = "click_events";
pub const CLICK_ROUTING_KEY: &str = "click.recorded";
pub const DLX_EXCHANGE: &str = "rust_gon.dlx";
pub const CLICK_DLQ: &str = "click_events.dlq";

#[derive(Debug, Clone)]
pub struct RabbitTopology {
    pub exchange: String,
    pub queue: String,
    pub routing_key: String,
    pub dlx: String,
    pub dlq: String,
}

impl Default for RabbitTopology {
    fn default() -> Self {
        Self {
            exchange: EVENTS_EXCHANGE.to_string(),
            queue: CLICK_QUEUE.to_string(),
            routing_key: CLICK_ROUTING_KEY.to_string(),
            dlx: DLX_EXCHANGE.to_string(),
            dlq: CLICK_DLQ.to_string(),
        }
    }
}

pub async fn connect_and_declare(
    rabbitmq_url: &str,
    topology: &RabbitTopology,
) -> Result<(Connection, Channel), lapin::Error> {
    let conn = Connection::connect(rabbitmq_url, ConnectionProperties::default()).await?;
    let channel = conn.create_channel().await?;
    declare_topology(&channel, topology).await?;
    Ok((conn, channel))
}

pub async fn declare_topology(
    channel: &Channel,
    topology: &RabbitTopology,
) -> Result<(), lapin::Error> {
    let durable_direct = ExchangeDeclareOptions {
        durable: true,
        ..Default::default()
    };
    channel
        .exchange_declare(
            &topology.dlx,
            ExchangeKind::Direct,
            durable_direct,
            FieldTable::default(),
        )
        .await?;

    let durable_queue = QueueDeclareOptions {
        durable: true,
        ..Default::default()
    };
    channel
        .queue_declare(&topology.dlq, durable_queue, FieldTable::default())
        .await?;
    channel
        .queue_bind(
            &topology.dlq,
            &topology.dlx,
            &topology.routing_key,
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await?;

    channel
        .exchange_declare(
            &topology.exchange,
            ExchangeKind::Direct,
            durable_direct,
            FieldTable::default(),
        )
        .await?;

    let mut args = FieldTable::default();
    args.insert(
        ShortString::from("x-dead-letter-exchange"),
        AMQPValue::LongString(topology.dlx.clone().into()),
    );
    args.insert(
        ShortString::from("x-dead-letter-routing-key"),
        AMQPValue::LongString(topology.routing_key.clone().into()),
    );
    channel
        .queue_declare(&topology.queue, durable_queue, args)
        .await?;
    channel
        .queue_bind(
            &topology.queue,
            &topology.exchange,
            &topology.routing_key,
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await?;

    Ok(())
}

#[derive(Clone)]
pub struct RabbitMqEventPublisher {
    channel: Channel,
    topology: RabbitTopology,
}

impl RabbitMqEventPublisher {
    pub async fn connect(
        rabbitmq_url: &str,
        topology: RabbitTopology,
    ) -> Result<Self, PublishError> {
        let (_conn, channel) = connect_and_declare(rabbitmq_url, &topology)
            .await
            .map_err(|err| PublishError::Backend(err.to_string()))?;
        Ok(Self { channel, topology })
    }

    pub fn from_channel(channel: Channel, topology: RabbitTopology) -> Self {
        Self { channel, topology }
    }

    pub async fn publish_raw(&self, payload: &[u8]) -> Result<(), PublishError> {
        let props = BasicProperties::default()
            .with_delivery_mode(2)
            .with_content_type("application/json".into());

        self.channel
            .basic_publish(
                &self.topology.exchange,
                &self.topology.routing_key,
                BasicPublishOptions::default(),
                payload,
                props,
            )
            .await
            .map_err(|err| PublishError::Backend(err.to_string()))?
            .await
            .map_err(|err| PublishError::Backend(err.to_string()))?;

        Ok(())
    }
}

#[async_trait]
impl EventPublisher for RabbitMqEventPublisher {
    async fn publish_click(&self, event: &ClickEvent) -> Result<(), PublishError> {
        let payload =
            serde_json::to_vec(event).map_err(|err| PublishError::Backend(err.to_string()))?;
        self.publish_raw(&payload).await
    }
}

pub async fn start_consumer(
    channel: &Channel,
    queue: &str,
    consumer_tag: &str,
    prefetch: u16,
) -> Result<Consumer, lapin::Error> {
    if prefetch > 0 {
        channel
            .basic_qos(prefetch, BasicQosOptions::default())
            .await?;
    }
    channel
        .basic_consume(
            queue,
            consumer_tag,
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
}
